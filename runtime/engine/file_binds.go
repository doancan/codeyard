package main

import (
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"github.com/hashicorp/yamux"
	"github.com/hugelgupf/p9/fsimpl/composefs"
	"github.com/hugelgupf/p9/fsimpl/templatefs"
	"github.com/hugelgupf/p9/linux"
	"github.com/hugelgupf/p9/p9"
	"golang.org/x/sys/unix"
)

// A run holds the selected inode open, including across host renames. The
// exported filesystem has one leaf and never opens the file's parent.
type fileExport struct {
	p9.DefaultWalkGetAttr
	templatefs.ReadOnlyFile
	templatefs.NilCloser
	file *os.File
	ro   bool
}

func (f *fileExport) Walk(names []string) ([]p9.QID, p9.File, error) {
	if len(names) != 0 {
		return nil, nil, linux.ENOTDIR
	}
	return nil, f, nil
}
func (f *fileExport) GetAttr(req p9.AttrMask) (p9.QID, p9.AttrMask, p9.Attr, error) {
	info, err := f.file.Stat()
	if err != nil {
		return p9.QID{}, p9.AttrMask{}, p9.Attr{}, err
	}
	stat := info.Sys().(*syscall.Stat_t)
	t := info.ModTime()
	valid := p9.AttrMask{Mode: true, UID: true, GID: true, NLink: true, Size: true, MTime: true, Blocks: true}
	attr := p9.Attr{
		Mode: p9.ModeRegular | p9.FileMode(info.Mode().Perm()),
		UID:  p9.UID(stat.Uid), GID: p9.GID(stat.Gid), NLink: p9.NLink(stat.Nlink),
		Size: uint64(info.Size()), BlockSize: 4096, Blocks: uint64(stat.Blocks),
		MTimeSeconds: uint64(t.Unix()), MTimeNanoSeconds: uint64(t.Nanosecond()),
	}
	return p9.QID{Path: 1}, valid, attr, nil
}
func (f *fileExport) Open(flags p9.OpenFlags) (p9.QID, uint32, error) {
	if f.ro && flags.Mode() != p9.ReadOnly {
		return p9.QID{}, 0, linux.EROFS
	}
	return p9.QID{Path: 1}, 65536, nil
}
func (f *fileExport) ReadAt(buf []byte, off int64) (int, error) {
	return f.file.ReadAt(buf, off)
}
func (f *fileExport) WriteAt(buf []byte, off int64) (int, error) {
	if f.ro {
		return 0, linux.EROFS
	}
	return f.file.WriteAt(buf, off)
}
func (f *fileExport) FSync() error { return f.file.Sync() }
func (f *fileExport) StatFS() (p9.FSStat, error) {
	return p9.FSStat{BlockSize: 4096, NameLength: 255}, nil
}
func (f *fileExport) SetAttr(mask p9.SetAttrMask, a p9.SetAttr) error {
	if f.ro {
		return linux.EROFS
	}
	if !mask.IsSubsetOf(p9.SetAttrMask{Size: true, Permissions: true, CTime: true, MTime: true, ATime: true, MTimeNotSystemTime: true, ATimeNotSystemTime: true}) {
		return linux.EOPNOTSUPP
	}
	if mask.Permissions {
		if err := f.file.Chmod(os.FileMode(a.Permissions) & os.ModePerm); err != nil {
			return err
		}
	}
	if mask.Size {
		if err := f.file.Truncate(int64(a.Size)); err != nil {
			return err
		}
	}
	if mask.ATime || mask.MTime {
		raw, err := f.file.SyscallConn()
		if err != nil {
			return err
		}
		var opErr error
		err = raw.Control(func(fd uintptr) {
			var st unix.Stat_t
			if opErr = unix.Fstat(int(fd), &st); opErr != nil {
				return
			}
			now := time.Now().UnixNano()
			at, mt := st.Atim.Nano(), st.Mtim.Nano()
			if mask.ATime {
				at = now
				if mask.ATimeNotSystemTime {
					at = time.Unix(int64(a.ATimeSeconds), int64(a.ATimeNanoSeconds)).UnixNano()
				}
			}
			if mask.MTime {
				mt = now
				if mask.MTimeNotSystemTime {
					mt = time.Unix(int64(a.MTimeSeconds), int64(a.MTimeNanoSeconds)).UnixNano()
				}
			}
			opErr = unix.Futimes(int(fd), []unix.Timeval{unix.NsecToTimeval(at), unix.NsecToTimeval(mt)})
		})
		if err != nil {
			return err
		}
		return opErr
	}
	return nil
}

func (e *engine) fileBindSpec(c *container) (spec, []shared.Volume, error) {
	s := c.Spec
	var files []shared.Volume
	selectFile := func(source, target string, ro bool) (bool, error) {
		if source == sshAgentMount && runtime.GOOS == "darwin" {
			v, err := e.exportSSHAgent(c, target, ro)
			if err != nil {
				return false, err
			}
			files = append(files, v)
			return true, nil
		}
		path, err := filepath.EvalSymlinks(source)
		if err != nil {
			return false, err
		}
		info, err := os.Stat(path)
		if err != nil {
			return false, err
		}
		if info.IsDir() {
			return false, nil
		}
		if !info.Mode().IsRegular() {
			return false, fmt.Errorf("expected regular file or directory at %s", source)
		}
		mode := os.O_RDONLY
		if !ro {
			mode = os.O_RDWR
		}
		f, err := os.OpenFile(path, mode|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
		if err != nil {
			return false, err
		}
		pinned, err := f.Stat()
		if err != nil || !os.SameFile(info, pinned) {
			f.Close()
			return false, fmt.Errorf("bind source changed: %s", source)
		}
		key := makeID()
		e.fileExports.Store(key, &fileExport{file: f, ro: ro})
		c.fileKeys = append(c.fileKeys, key)
		files = append(files, shared.Volume{Name: key, Target: target, ReadOnly: ro, BindFile: true})
		return true, nil
	}
	s.HostConfig.Binds = nil
	mounts := append([]mount(nil), c.Spec.HostConfig.Mounts...)
	for _, b := range c.Spec.HostConfig.Binds {
		parts := strings.Split(b, ":")
		if len(parts) < 2 || len(parts) > 3 || len(parts) == 3 && parts[2] != "ro" && parts[2] != "rw" {
			return s, nil, fmt.Errorf("invalid bind mount %q", b)
		}
		if validName.MatchString(parts[0]) {
			mounts = append(mounts, mount{Type: "volume", Source: parts[0], Target: parts[1], ReadOnly: len(parts) == 3 && parts[2] == "ro"})
			continue
		}
		if filepath.IsAbs(parts[0]) {
			file, err := selectFile(parts[0], parts[1], len(parts) == 3 && parts[2] == "ro")
			if err != nil {
				return s, nil, err
			}
			if file {
				continue
			}
		}
		s.HostConfig.Binds = append(s.HostConfig.Binds, b)
	}
	s.HostConfig.Mounts = nil
	for _, m := range mounts {
		if m.Type == "volume" {
			resolved, err := e.resolveVolumeMount(m)
			if err != nil {
				return s, nil, err
			}
			m = resolved
		} else if m.Type == "bind" {
			file, err := selectFile(m.Source, m.Target, m.ReadOnly)
			if err != nil {
				return s, nil, err
			}
			if file {
				continue
			}
		}
		s.HostConfig.Mounts = append(s.HostConfig.Mounts, m)
	}
	for _, v := range files {
		if !filepath.IsAbs(v.Target) || v.Target == "/" || filepath.Clean(v.Target) != v.Target {
			return s, nil, fmt.Errorf("invalid file bind destination %q", v.Target)
		}
	}
	return s, files, nil
}

// Give this VM a private bidirectional channel, independent of its network.
func (e *engine) attachFilePort(cmd *exec.Cmd) (*os.File, error) {
	pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_STREAM, 0)
	if err != nil {
		return nil, err
	}
	unix.CloseOnExec(pair[0])
	unix.CloseOnExec(pair[1])
	host := os.NewFile(uintptr(pair[0]), "file-bind-host")
	conn, err := net.FileConn(host)
	host.Close()
	guest := os.NewFile(uintptr(pair[1]), "file-bind-guest")
	if err != nil {
		guest.Close()
		return nil, err
	}
	cmd.Env = append(cmd.Env, fmt.Sprintf("CODEYARD_RUNTIME_FILE_FD=%d", 3+len(cmd.ExtraFiles)))
	cmd.ExtraFiles = append(cmd.ExtraFiles, guest)
	go func() {
		defer conn.Close()
		config := yamux.DefaultConfig()
		config.EnableKeepAlive = false
		session, err := yamux.Server(conn, config)
		if err != nil {
			return
		}
		defer session.Close()
		for {
			stream, err := session.Accept()
			if err != nil {
				return
			}
			go e.serveFileExport(stream)
		}
	}()
	return guest, nil
}
func (e *engine) serveFileExport(stream net.Conn) {
	defer stream.Close()
	var key [64]byte
	if _, err := io.ReadFull(stream, key[:]); err != nil {
		return
	}
	if agent, ok := e.agentExports.Load(string(key[:])); ok {
		agent.(*sshAgentExport).serve(stream)
		return
	}
	export, ok := e.fileExports.Load(string(key[:]))
	if !ok {
		return
	}
	tree, err := composefs.New(composefs.WithFile("entry", export.(*fileExport)))
	if err != nil {
		return
	}
	_ = p9.NewServer(tree).Handle(stream, stream)
}
