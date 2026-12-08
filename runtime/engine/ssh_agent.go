package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"

	"codeyard/runtime/shared"
)

const sshAgentMount = "/run/host-services/ssh-auth.sock"

type sshAgentExport struct {
	path   string
	ctx    context.Context
	cancel context.CancelFunc
}

func (e *engine) exportSSHAgent(c *container, target string, ro bool) (shared.Volume, error) {
	path := os.Getenv("SSH_AUTH_SOCK")
	info, err := os.Stat(path)
	if !filepath.IsAbs(path) || err != nil || info.Mode()&os.ModeSocket == 0 {
		return shared.Volume{}, fmt.Errorf("SSH agent mount requires an active SSH_AUTH_SOCK in the runtime environment")
	}
	key := makeID()
	ctx, cancel := context.WithCancel(context.Background())
	e.agentExports.Store(key, &sshAgentExport{path, ctx, cancel})
	c.fileKeys = append(c.fileKeys, key)
	return shared.Volume{Name: key, Target: target, ReadOnly: ro, BindFile: true, SSHAgent: true}, nil
}

// Keep one upstream connection per client so OpenSSH destination constraints
// retain their session binding. Workloads may list keys and request signatures.
func (a *sshAgentExport) serve(client net.Conn) {
	upstream, err := (&net.Dialer{}).DialContext(a.ctx, "unix", a.path)
	if err != nil {
		return
	}
	defer upstream.Close()
	stop := context.AfterFunc(a.ctx, func() { client.Close(); upstream.Close() })
	defer stop()
	for {
		request, err := readAgentPacket(client)
		if err != nil {
			return
		}
		if !allowedAgentRequest(request) {
			if err := writeAgentPacket(client, []byte{5}); err != nil { // SSH_AGENT_FAILURE
				return
			}
			continue
		}
		if writeAgentPacket(upstream, request) != nil {
			return
		}
		response, err := readAgentPacket(upstream)
		if err != nil || writeAgentPacket(client, response) != nil {
			return
		}
	}
}

func allowedAgentRequest(request []byte) bool {
	const sessionBind = "session-bind@openssh.com"
	switch request[0] {
	case 11, 13: // SSH2_AGENTC_REQUEST_IDENTITIES, SSH2_AGENTC_SIGN_REQUEST
		return true
	case 27: // SSH_AGENTC_EXTENSION
		return len(request) >= 5 && binary.BigEndian.Uint32(request[1:5]) == uint32(len(sessionBind)) &&
			bytes.HasPrefix(request[5:], []byte(sessionBind))
	default:
		return false
	}
}

func readAgentPacket(r io.Reader) ([]byte, error) {
	var header [4]byte
	if _, err := io.ReadFull(r, header[:]); err != nil {
		return nil, err
	}
	size := binary.BigEndian.Uint32(header[:])
	if size == 0 || size > 256*1024 {
		return nil, fmt.Errorf("invalid SSH agent message length")
	}
	data := make([]byte, size)
	_, err := io.ReadFull(r, data)
	return data, err
}

func writeAgentPacket(w io.Writer, data []byte) error {
	if err := binary.Write(w, binary.BigEndian, uint32(len(data))); err != nil {
		return err
	}
	_, err := w.Write(data)
	return err
}
