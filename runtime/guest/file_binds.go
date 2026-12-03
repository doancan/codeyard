package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/hanwen/go-fuse/v2/fs"
	"github.com/hanwen/go-fuse/v2/fuse"
	"github.com/hugelgupf/p9/linux"
	"github.com/hugelgupf/p9/p9"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	"github.com/hashicorp/yamux"
	"golang.org/x/sys/unix"
)

const fileSocket = "/run/codeyard-file-transport.sock"

// Mounts outlive the setup command. The VM owns the file transport until shutdown.
func serveFileTransport() error {
	kind, err := os.ReadFile("/codeyard-file-port")
	if err != nil {
		return err
	}
	var dev *os.File
	if string(kind) == "vsock" {
		fd, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
		if err != nil {
			return err
		}
		if err := unix.Connect(fd, &unix.SockaddrVM{CID: unix.VMADDR_CID_HOST, Port: 131073}); err != nil {
			unix.Close(fd)
			return err
		}
		dev = os.NewFile(uintptr(fd), "file-vsock")
	} else {
		ports, _ := filepath.Glob("/sys/class/virtio-ports/*/name")
		for _, p := range ports {
			name, _ := os.ReadFile(p)
			if strings.TrimSpace(string(name)) == "org.codeyard.files" {
				dev, err = os.OpenFile(filepath.Join("/dev", filepath.Base(filepath.Dir(p))), os.O_RDWR, 0)
				break
			}
		}
		if dev == nil && err == nil {
			return fmt.Errorf("guest file port missing")
		}
	}
	if err != nil {
		return err
	}
	defer dev.Close()
	session, err := yamux.Client(dev, nil)
	if err != nil {
		return err
	}
	defer session.Close()
	l, err := net.Listen("unix", fileSocket)
	if err != nil {
		return err
	}
	defer l.Close()
	go func() { <-session.CloseChan(); l.Close() }()
	for {
		local, err := l.Accept()
		if err != nil {
			return err
		}
		go serveFileMount(local, session)

	}
}

type fileMountRequest struct {
	Token                         string
	ReadOnly, Dedicated, SSHAgent bool
}
type fileMountReply struct{ Path, Error string }

func serveFileMount(local net.Conn, session *yamux.Session) {
	defer local.Close()
	var req fileMountRequest
	if err := json.NewDecoder(local).Decode(&req); err != nil {
		return
	}
	mount := mountRemoteFile
	if req.SSHAgent {
		mount = mountAgentSocket
	}
	dir, release, err := mount(session, req)
	if err != nil {
		json.NewEncoder(local).Encode(fileMountReply{Error: err.Error()})
		return
	}
	defer release()
	if err := json.NewEncoder(local).Encode(fileMountReply{Path: filepath.Join(dir, "entry")}); err != nil {
		return
	}
	if req.Dedicated {
		<-session.CloseChan()
	} else {
		io.Copy(io.Discard, local)
	}
}
func mountRemoteFile(session *yamux.Session, req fileMountRequest) (string, func(), error) {
	key, err := hex.DecodeString(req.Token)
	if err != nil || len(key) != 32 {
		return "", nil, fmt.Errorf("invalid file handle")
	}
	stream, err := session.Open()
	if err != nil {
		return "", nil, err
	}
	ok := false
	defer func() {
		if !ok {
			stream.Close()
		}
	}()
	if _, err := io.WriteString(stream, req.Token); err != nil {
		return "", nil, err
	}
	client, err := p9.NewClient(stream)
	if err != nil {
		return "", nil, err
	}
	root, err := client.Attach("")
	if err != nil {
		return "", nil, err
	}
	_, leaf, err := root.Walk([]string{"entry"})
	if err != nil {
		return "", nil, err
	}
	mode := p9.ReadWrite
	if req.ReadOnly {
		mode = p9.ReadOnly
	}
	if _, _, err := leaf.Open(mode); err != nil {
		return "", nil, err
	}
	dir, err := os.MkdirTemp("/run", "file-bind-")
	if err != nil {
		return "", nil, err
	}
	flags := uintptr(unix.MS_NODEV | unix.MS_NOSUID)
	if req.ReadOnly {
		flags |= unix.MS_RDONLY
	}
	node := &fileExportRoot{leaf: leaf}
	zero := time.Duration(0)
	server, err := fs.Mount(dir, node, &fs.Options{
		MountOptions: fuse.MountOptions{
			AllowOther: true, DirectMountStrict: true, DirectMountFlags: flags,
			Options:           []string{"default_permissions"},
			ExtraCapabilities: fuse.CAP_DIRECT_IO_ALLOW_MMAP,
		},
		NullPermissions: true, AttrTimeout: &zero, EntryTimeout: &zero,
	})
	if err != nil {
		os.Remove(dir)
		return "", nil, err
	}
	ok = true
	return dir, func() { unix.Unmount(dir, unix.MNT_DETACH); client.Close(); server.Wait(); os.Remove(dir) }, nil
}

type fileExportRoot struct {
	fs.Inode
	leaf p9.File
}

func (n *fileExportRoot) OnAdd(ctx context.Context) {
	n.AddChild("entry", n.NewPersistentInode(ctx, &remoteFile{leaf: n.leaf}, fs.StableAttr{Mode: unix.S_IFREG}), false)
}

// Direct I/O reads the host inode on each call, including after an external truncate.
type remoteFile struct {
	fs.Inode
	leaf p9.File
}

func remoteErr(err error) syscall.Errno {
	if err == nil {
		return 0
	}
	var remote linux.Errno
	if errors.As(err, &remote) {
		return syscall.Errno(remote)
	}
	var e syscall.Errno
	if errors.As(err, &e) {
		return e
	}
	return syscall.EIO
}
func (n *remoteFile) Getattr(ctx context.Context, h fs.FileHandle, out *fuse.AttrOut) syscall.Errno {
	_, _, a, err := n.leaf.GetAttr(p9.AttrMaskAll)
	if err != nil {
		return remoteErr(err)
	}
	out.Mode = uint32(a.Mode)
	out.Size = a.Size
	out.Blocks = a.Blocks
	out.Nlink = uint32(a.NLink)
	out.Uid = uint32(a.UID)
	out.Gid = uint32(a.GID)
	out.Mtime = a.MTimeSeconds
	out.Mtimensec = uint32(a.MTimeNanoSeconds)
	out.Blksize = uint32(a.BlockSize)
	return 0
}
func (n *remoteFile) Open(context.Context, uint32) (fs.FileHandle, uint32, syscall.Errno) {
	return nil, fuse.FOPEN_DIRECT_IO, 0
}
func (n *remoteFile) Read(ctx context.Context, h fs.FileHandle, buf []byte, off int64) (fuse.ReadResult, syscall.Errno) {
	num, err := n.leaf.ReadAt(buf, off)
	if err == io.EOF {
		err = nil
	}
	return fuse.ReadResultData(buf[:num]), remoteErr(err)
}
func (n *remoteFile) Write(ctx context.Context, h fs.FileHandle, buf []byte, off int64) (uint32, syscall.Errno) {
	num, err := n.leaf.WriteAt(buf, off)
	return uint32(num), remoteErr(err)
}
func (n *remoteFile) Fsync(ctx context.Context, h fs.FileHandle, flags uint32) syscall.Errno {
	return remoteErr(n.leaf.FSync())
}
func (n *remoteFile) Setattr(ctx context.Context, h fs.FileHandle, in *fuse.SetAttrIn, out *fuse.AttrOut) syscall.Errno {
	var mask p9.SetAttrMask
	var a p9.SetAttr
	a.Size, mask.Size = in.GetSize()
	if mode, ok := in.GetMode(); ok {
		mask.Permissions = true
		a.Permissions = p9.FileMode(mode)
	}
	if uid, ok := in.GetUID(); ok {
		mask.UID = true
		a.UID = p9.UID(uid)
	}
	if gid, ok := in.GetGID(); ok {
		mask.GID = true
		a.GID = p9.GID(gid)
	}
	if t, ok := in.GetATime(); ok {
		mask.ATime = true
		mask.ATimeNotSystemTime = true
		a.ATimeSeconds = uint64(t.Unix())
		a.ATimeNanoSeconds = uint64(t.Nanosecond())
	}
	if t, ok := in.GetMTime(); ok {
		mask.MTime = true
		mask.MTimeNotSystemTime = true
		a.MTimeSeconds = uint64(t.Unix())
		a.MTimeNanoSeconds = uint64(t.Nanosecond())
	}
	if err := n.leaf.SetAttr(mask, a); err != nil {
		return remoteErr(err)
	}
	return n.Getattr(ctx, h, out)
}

func mountFileExport(v shared.Volume, dedicated bool) (string, func(), error) {
	key, err := hex.DecodeString(v.Name)
	if err != nil || len(key) != 32 {
		return "", nil, fmt.Errorf("invalid file handle")
	}
	deadline := time.Now().Add(5 * time.Second)
	var conn *net.UnixConn
	for {
		conn, err = net.DialUnix("unix", nil, &net.UnixAddr{Name: fileSocket, Net: "unix"})
		if err == nil {
			break
		}
		if time.Now().After(deadline) {
			return "", nil, err
		}
		time.Sleep(10 * time.Millisecond)
	}
	var reply fileMountReply
	if err = json.NewEncoder(conn).Encode(fileMountRequest{Token: v.Name, ReadOnly: v.ReadOnly, Dedicated: dedicated, SSHAgent: v.SSHAgent}); err == nil {
		err = json.NewDecoder(conn).Decode(&reply)
	}
	if err == nil && reply.Error != "" {
		err = errors.New(reply.Error)
	}
	if err != nil {
		conn.Close()
		return "", nil, err
	}
	return reply.Path, func() { conn.Close() }, nil

}

func mountDedicatedFiles() error {
	data, err := os.ReadFile(configPath)
	if err != nil {
		return err
	}
	var cfg struct{ CodeyardBindFiles []shared.Volume }
	if err := json.Unmarshal(data, &cfg); err != nil {
		return err
	}
	cmd := exec.Command("/codeyard-agent", "file-transport")
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		return err
	}
	for _, v := range cfg.CodeyardBindFiles {
		file, release, err := mountFileExport(v, true)
		if err != nil {
			return err
		}
		err = bindToWorkload(file, v.Target, v.ReadOnly)
		release()
		if err != nil {
			return err
		}
	}
	return nil
}
