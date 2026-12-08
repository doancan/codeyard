package main

import (
	"codeyard/runtime/shared"
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/google/nftables"
	"github.com/google/nftables/binaryutil"
	"github.com/google/nftables/expr"
	"github.com/hashicorp/yamux"
	"github.com/vishvananda/netlink"
	"github.com/vishvananda/netns"
	"golang.org/x/sys/unix"
)

// The helper owns the sockets for one control connection. Closing the host
// stream releases the listeners and terminates all of its active relays.
func serveHostLoopback(input io.Reader, output io.Writer, req shared.Request, dedicated bool) {
	gateway := hostGateway()
	if req.BridgeLoopback {
		if req.ForwardIPv6 {
			gateway = req.BridgeGateway6
			ip := net.ParseIP(gateway)
			if ip == nil || ip.To4() != nil || !ip.IsGlobalUnicast() {
				return
			}
		}
		if !req.HostLoopbackTunnel || net.ParseIP(gateway) == nil {
			return
		}
		gateway = "bridge:" + gateway
	} else if req.HostLoopbackTunnel {
		gateway = "control"
		if req.ForwardIPv6 {
			gateway = "control6"
		}
	} else if net.ParseIP(gateway).To4() == nil {
		return
	}
	if req.UDP {
		gateway += "-udp"
	}
	cmd := exec.Command("/codeyard-agent", "host-loopback", gateway)
	var namespace netns.NsHandle
	if !dedicated {
		projectMu.Lock()
		ns := activeNet[req.ID]
		ctx := hostLoopbackContext
		if req.BridgeLoopback {
			if ns == nil || ns == hostNetworkNS || defaultPort(ns.ports) < 0 {
				projectMu.Unlock()
				return
			}
			ctx = context.Background()
		} else if ns == nil || ns != hostNetworkNS {
			projectMu.Unlock()
			return
		}
		fd, err := unix.FcntlInt(uintptr(ns.fd), unix.F_DUPFD_CLOEXEC, 0)
		projectMu.Unlock()
		if err != nil {
			return
		}
		namespace = netns.NsHandle(fd)
		file := os.NewFile(uintptr(fd), "workload-network")
		defer file.Close()
		cmd = exec.CommandContext(ctx, "/bin/busybox", "nsenter", "--net=/proc/self/fd/3", "/codeyard-agent", "host-loopback", gateway)
		cmd.ExtraFiles = []*os.File{file}
	}
	if req.BridgeLoopback && req.ForwardIPv6 {
		if dedicated {
			var err error
			namespace, err = netns.Get()
			if err != nil {
				return
			}
			defer namespace.Close()
		}
		release, err := acquireBridgeRoute(namespace, req.BridgeGateway6)
		if err != nil {
			return
		}
		defer release()
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return
	}
	if req.HostLoopbackTunnel {
		cmd.Stdout = output
	}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		stdin.Close()
		return
	}
	go func() { io.Copy(stdin, input); stdin.Close() }()
	_ = cmd.Wait()
}

func hostLoopback(gateway string) error {
	udp := strings.HasSuffix(gateway, "-udp")
	gateway = strings.TrimSuffix(gateway, "-udp")
	bridgeGateway, bridge := strings.CutPrefix(gateway, "bridge:")
	if bridge {
		if net.ParseIP(bridgeGateway) == nil {
			return fmt.Errorf("invalid bridge gateway")
		}
		gateway = "control"
		if net.ParseIP(bridgeGateway).To4() == nil {
			gateway = "control6"
		}
	}
	var updates io.Reader = os.Stdin
	dialHost := func(port uint16) (net.Conn, error) {
		return net.DialTimeout("tcp4", net.JoinHostPort(gateway, strconv.Itoa(int(port))), 3*time.Second)
	}
	ipv6 := gateway == "control6"
	if gateway == "control" || ipv6 {
		session, err := yamux.Client(struct {
			io.ReadCloser
			io.Writer
		}{os.Stdin, os.Stdout}, nil)
		if err != nil {
			return err
		}
		defer session.Close()
		stream, err := session.Accept()
		if err != nil {
			return err
		}
		defer stream.Close()
		updates = stream
		dialHost = func(port uint16) (net.Conn, error) {
			conn, err := session.Open()
			if err != nil {
				return nil, err
			}
			if err = binary.Write(conn, binary.BigEndian, port); err != nil {
				conn.Close()
				return nil, err
			}
			return conn, nil
		}
	} else if net.ParseIP(gateway).To4() == nil {
		return fmt.Errorf("invalid host gateway")
	}
	network, local, relay, name := "tcp4", "127.0.0.1", "127.0.0.2", "codeyard_host_loopback"
	if ipv6 {
		network, local, relay, name = "tcp6", "::1", "fd63:7964::2", "codeyard_host_loopback6"
		if udp {
			relay = "fd63:7964::3"
		}
	}
	if bridge {
		local, name = bridgeGateway, "codeyard_bridge_loopback"
		if ipv6 {
			relay = "::1"
			name += "6"
		}
	}
	if udp {
		network = strings.Replace(network, "tcp", "udp", 1)
		name += "_udp"
	}
	lock, err := os.OpenFile("/run/"+name+".lock", os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return err
	}
	defer lock.Close()
	// Protocols use separate lock files. Each namespace owns one byte so
	// reconnecting helpers serialize without retaining files for departed VMs.
	var region unix.Flock_t
	if bridge {
		var ns unix.Stat_t
		if err := unix.Stat("/proc/self/ns/net", &ns); err != nil {
			return err
		}
		region = unix.Flock_t{Type: unix.F_WRLCK, Start: int64(ns.Ino), Len: 1}
	}
	var firewall *nftables.Conn
	var table *nftables.Table
	var mapping *nftables.Set
	var installed []uint16
	defer func() {
		if firewall != nil {
			firewall.DelTable(table)
			_ = firewall.Flush()
		}
	}()
	listen := net.ListenConfig{Control: func(_, _ string, c syscall.RawConn) error {
		var optionErr error
		if err := c.Control(func(fd uintptr) { optionErr = unix.BindToDevice(int(fd), "lo") }); err != nil {
			return err
		}
		return optionErr
	}}
	type relaySocket struct {
		io.Closer
		port uint16
	}
	active := map[uint16]*relaySocket{}
	var localUDP atomic.Pointer[map[uint16]bool]
	defer func() {
		for _, l := range active {
			l.Close()
		}
	}()
	dec := json.NewDecoder(updates)
	for {
		var ports []uint16
		if err := dec.Decode(&ports); err != nil {
			if err == io.EOF {
				return nil
			}
			return err
		}
		if udp && !bridge {
			bound, err := localDatagramPorts(network)
			if err != nil {
				return err
			}
			localUDP.Store(&bound)
		}
		if firewall == nil {
			if bridge {
				err = unix.FcntlFlock(lock.Fd(), unix.F_OFD_SETLK, &region)
			} else {
				err = unix.Flock(int(lock.Fd()), unix.LOCK_EX|unix.LOCK_NB)
			}
			if err != nil {
				if errors.Is(err, unix.EWOULDBLOCK) {
					continue
				}
				return err
			}
			if ipv6 && !bridge {
				lo, err := netlink.LinkByName("lo")
				if err != nil {
					return err
				}
				addr, err := netlink.ParseAddr(relay + "/128")
				if err != nil {
					return err
				}
				addr.Scope = unix.RT_SCOPE_HOST
				if err = netlink.AddrAdd(lo, addr); err == nil {
					defer netlink.AddrDel(lo, addr)
				} else if !errors.Is(err, unix.EEXIST) {
					return err
				}
			}
			firewall, table, mapping, err = loopbackFirewall(name, local, relay, ipv6, udp)
			if err != nil {
				return err
			}
		} else if installed != nil && slices.Equal(installed, ports) {
			continue
		}
		wanted := make(map[uint16]bool, len(ports))
		for _, p := range ports {
			if p == 0 || wanted[p] {
				continue
			}
			wanted[p] = true
			if active[p] != nil {
				continue
			}
			port := strconv.Itoa(int(p))
			dial := func() (net.Conn, error) { return dialHost(p) }
			if udp {
				socket, err := listen.ListenPacket(context.Background(), network, net.JoinHostPort(relay, "0"))
				if err != nil {
					continue
				}
				l := socket.(*net.UDPConn)
				active[p] = &relaySocket{l, uint16(l.LocalAddr().(*net.UDPAddr).Port)}
				go shared.ServeUDPPeers(l, func() bool { return !bridge && (*localUDP.Load())[p] }, func(isLocal bool) (net.Conn, error) {
					if isLocal {
						return dialGuestLocal(network, net.JoinHostPort(local, port))
					}
					stream, err := dial()
					if err != nil {
						return nil, err
					}
					return shared.DatagramStream{Conn: stream}, nil
				})
				continue
			}
			l, err := listen.Listen(context.Background(), network, net.JoinHostPort(relay, "0"))
			if err != nil {
				continue
			}
			active[p] = &relaySocket{l, uint16(l.Addr().(*net.TCPAddr).Port)}
			target := dial
			if !bridge {
				target = func() (net.Conn, error) {
					peer, err := dialGuestLocal(network, net.JoinHostPort(local, port))
					if errors.Is(err, syscall.ECONNREFUSED) {
						return dial()
					}
					return peer, err
				}
			}
			go relayHostListener(l, target)
		}
		firewall.FlushSet(mapping)
		entries := make([]nftables.SetElement, 0, len(wanted))
		for port := range wanted {
			if l := active[port]; l != nil {
				to := l.port
				entries = append(entries, nftables.SetElement{Key: binaryutil.BigEndian.PutUint16(port), Val: binaryutil.BigEndian.PutUint16(to)})
			}
		}
		if len(entries) > 0 {
			if err := firewall.SetAddElements(mapping, entries); err != nil {
				return err
			}
		}
		if err := firewall.Flush(); err != nil {
			return err
		}
		installed = nil
		if len(entries) == len(wanted) {
			installed = append([]uint16{}, ports...)
		}
		for p, l := range active {
			if !wanted[p] {
				l.Close()
				delete(active, p)
			}
		}
	}
}

// Match original loopback destinations in one kernel map. All relay sockets
// listen on an alternate address and ephemeral port, leaving real ports free.
func loopbackFirewall(name, local, relay string, ipv6, udp bool) (*nftables.Conn, *nftables.Table, *nftables.Set, error) {
	fw, err := nftables.New()
	if err != nil {
		return nil, nil, nil, err
	}
	family, offset, proto := nftables.TableFamilyIPv4, uint32(16), uint32(unix.NFPROTO_IPV4)
	from, to := net.ParseIP(local).To4(), net.ParseIP(relay).To4()
	if ipv6 {
		family, offset, proto = nftables.TableFamilyIPv6, 24, unix.NFPROTO_IPV6
		from, to = net.ParseIP(local).To16(), net.ParseIP(relay).To16()
	}
	tables, err := fw.ListTablesOfFamily(family)
	if err != nil {
		return nil, nil, nil, err
	}
	for _, old := range tables {
		if old.Name == name {
			fw.DelTable(old)
		}
	}
	table := fw.AddTable(&nftables.Table{Name: name, Family: family})
	chain := fw.AddChain(&nftables.Chain{Name: "output", Table: table, Type: nftables.ChainTypeNAT, Hooknum: nftables.ChainHookOutput, Priority: nftables.ChainPriorityNATDest})
	mapping := &nftables.Set{Name: "ports", Table: table, KeyType: nftables.TypeInetService, DataType: nftables.TypeInetService, IsMap: true}
	if err := fw.AddSet(mapping, nil); err != nil {
		return nil, nil, nil, err
	}
	transport := byte(unix.IPPROTO_TCP)
	if udp {
		transport = unix.IPPROTO_UDP
	}
	fw.AddRule(&nftables.Rule{Table: table, Chain: chain, Exprs: []expr.Any{
		&expr.Meta{Key: expr.MetaKeyMARK, Register: 1},
		&expr.Cmp{Op: expr.CmpOpNeq, Register: 1, Data: binaryutil.NativeEndian.PutUint32(relayMark)},
		&expr.Meta{Key: expr.MetaKeyL4PROTO, Register: 1},
		&expr.Cmp{Op: expr.CmpOpEq, Register: 1, Data: []byte{transport}},
		&expr.Payload{DestRegister: 1, Base: expr.PayloadBaseNetworkHeader, Offset: offset, Len: uint32(len(from))},
		&expr.Cmp{Op: expr.CmpOpEq, Register: 1, Data: from},
		&expr.Payload{DestRegister: 1, Base: expr.PayloadBaseTransportHeader, Offset: 2, Len: 2},
		&expr.Lookup{SourceRegister: 1, DestRegister: 2, IsDestRegSet: true, SetName: mapping.Name, SetID: mapping.ID},
		&expr.Immediate{Register: 1, Data: to},
		&expr.NAT{Type: expr.NATTypeDestNAT, Family: proto, RegAddrMin: 1, RegProtoMin: 2},
	}})
	if err := fw.Flush(); err != nil {
		return nil, nil, nil, err
	}
	return fw, table, mapping, nil
}

const relayMark = 0x43594c42

// Bypass our own output rule when checking for a guest-local service.
// The application can bind the original port at any time.
func dialGuestLocal(network, address string) (net.Conn, error) {
	d := net.Dialer{Timeout: 3 * time.Second, Control: func(_, _ string, c syscall.RawConn) error {
		var optionErr error
		if err := c.Control(func(fd uintptr) { optionErr = unix.SetsockoptInt(int(fd), unix.SOL_SOCKET, unix.SO_MARK, relayMark) }); err != nil {
			return err
		}
		return optionErr
	}}
	return d.Dial(network, address)
}

func relayHostListener(l net.Listener, dial func() (net.Conn, error)) {
	slots := make(chan struct{}, 128)
	for {
		client, err := l.Accept()
		if err != nil {
			return
		}
		select {
		case slots <- struct{}{}:
			go func() {
				defer func() { <-slots }()
				defer client.Close()
				peer, err := dial()
				if err != nil {
					return
				}
				defer peer.Close()
				sent := make(chan struct{})
				go func() {
					io.Copy(peer, client)
					if half, ok := peer.(interface{ CloseWrite() error }); ok {
						half.CloseWrite()
					} else {
						peer.Close()
					}
					close(sent)
				}()
				io.Copy(client, peer)
				client.(*net.TCPConn).CloseWrite()
				<-sent
			}()
		default:
			client.Close()
		}
	}
}

// Include bound and connected sockets. A UDP server may connect to its first peer.
func localDatagramPorts(network string) (map[uint16]bool, error) {
	path, address := "/proc/net/udp", "0100007F"
	if network == "udp6" {
		path, address = "/proc/net/udp6", "00000000000000000000000001000000"
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	bound := map[uint16]bool{}
	for line := range strings.SplitSeq(string(data), "\n") {
		fields := strings.Fields(line)
		if len(fields) < 4 {
			continue
		}
		ip, port, ok := strings.Cut(fields[1], ":")
		if !ok || (ip != address && strings.Trim(ip, "0") != "") {
			continue
		}
		n, err := strconv.ParseUint(port, 16, 16)
		if err == nil {
			bound[uint16(n)] = true
		}
	}
	return bound, nil
}
