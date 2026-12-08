package main

import (
	"bytes"
	"codeyard/runtime/shared"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"golang.org/x/sys/unix"
)

// The project switch has a separate NAT NIC in the reserved runtime uplink range.
var qemuProjectNAT = netip.MustParsePrefix("10.239.0.0/24")

// Each project has a separate Ethernet switch. The only connections on it
// are the file-handle network devices given to the project's VMs.
type projectNetwork struct {
	Options                          map[string]string `json:",omitempty"`
	Internal, EnableIPv6, Attachable bool
	Created                          time.Time
	IPAM                             networkIPAM
	ID                               string `json:"Id"`
	Name                             string
	Labels                           map[string]string
	Driver, Scope                    string
	Subnet                           int `json:",omitempty"`
	ports                            map[string]ethernetPort
	macs                             map[string]string
}

const gatewayModeOption = "com.docker.network.bridge.gateway_mode_ipv4"
const inhibitIPv4Option = "com.docker.network.bridge.inhibit_ipv4"

func (n *projectNetwork) omitBridgeIPv4() bool {
	return n.Internal && (n.Options[gatewayModeOption] == "isolated" || n.Options[inhibitIPv4Option] == "true")
}

const iccOption = "com.docker.network.bridge.enable_icc"

func (n *projectNetwork) isolatePeers() bool { return n.Options[iccOption] == "false" }

const hostBindingOption = "com.docker.network.bridge.host_binding_ipv4"

const mtuOption = "com.docker.network.driver.mtu"

func (n *projectNetwork) mtu() int {
	mtu, _ := strconv.Atoi(n.Options[mtuOption])
	return mtu
}

type addressRequest struct{ IPv4Address, IPv6Address string }
type endpoint struct {
	MacAddress                        string          `json:",omitempty"`
	IPAMConfig                        *addressRequest `json:",omitempty"`
	NetworkID, IPAddress, IPv6Address string
	Aliases                           []string
}
type networking struct{ EndpointsConfig map[string]*endpoint }

func (e *engine) network(name string) *projectNetwork {
	if n := e.networks[name]; n != nil {
		return n
	}
	for _, n := range e.networks {
		if n.Name == name {
			return n
		}
	}
	return nil
}

var errNetworkMissing = errors.New("network not found")

func (e *engine) resolveNetwork(ref string) (*projectNetwork, error) {
	if n := e.network(ref); n != nil {
		return n, nil
	}
	var match *projectNetwork
	for id, n := range e.networks {
		if ref != "" && strings.HasPrefix(id, ref) {
			if match != nil {
				return nil, fmt.Errorf("ambiguous network ID %q", ref)
			}
			match = n
		}
	}
	if match == nil {
		return nil, fmt.Errorf("%w: %s", errNetworkMissing, ref)
	}
	return match, nil
}

func (c *container) networkPeer() string {
	return strings.TrimPrefix(c.Spec.HostConfig.NetworkMode, "container:")
}

func (c *container) joinsNetwork() bool {
	return strings.HasPrefix(c.Spec.HostConfig.NetworkMode, "container:")
}

// Standalone dedicated VMs reach the default bridge through the VM NAT device.
func (e *engine) implicitBridge(c *container) *projectNetwork {
	mode := c.Spec.HostConfig.NetworkMode
	if c.Backend == "dedicated" && !c.sharedGuest() && c.DefaultNAT && mode != "host" && mode != "none" && !c.joinsNetwork() {
		return e.network("bridge")
	}
	return nil
}

func (e *engine) assignNetwork(c *container) error {
	name := c.Spec.HostConfig.NetworkMode
	if c.sharedGuest() {
		if _, err := sharedVolumes(c.Spec.HostConfig); err != nil {
			return err
		}
	}
	points := c.Spec.NetworkingConfig.EndpointsConfig
	if c.Spec.MacAddress != "" && (name == "none" || name == "host" || c.joinsNetwork()) {
		return fmt.Errorf("a MAC address requires a bridge endpoint")
	}
	if name == "host" {
		if !c.supportsWorkloadControls() || c.Spec.Labels[machineLabel] != "" {
			return fmt.Errorf("host networking requires an application container")
		}
		for key, ep := range points {
			if key != "host" || ep != nil && (ep.IPAMConfig != nil || ep.MacAddress != "" || len(ep.Aliases) > 0) {
				return fmt.Errorf("host networking cannot be combined with project endpoints")
			}
		}
		c.DefaultNAT = c.Backend == "dedicated"
		return nil
	}
	if c.joinsNetwork() {
		peer := e.lookup(c.networkPeer())
		if peer == nil {
			return fmt.Errorf("network namespace container not found: %s", c.networkPeer())
		}
		if c.Backend == "dedicated" && peer.Backend == "dedicated" {
			if err := e.assignDedicatedPeer(c, peer); err != nil {
				return err
			}
		} else if !(c.sharedGuest() && peer.sharedGuest() && peer.PeerGroup == "" || c.Backend == "native" && peer.Backend == "native") {
			return fmt.Errorf("joining a container network namespace requires two shared workloads or two native Linux workloads")
		}
		h := c.Spec.HostConfig
		if len(points) != 0 || len(h.PortBindings) != 0 || h.PublishAllPorts || h.Configured() || len(h.ExtraHosts) != 0 || c.Spec.Hostname != c.ID[:12] || c.Spec.Domainname != "" {
			return fmt.Errorf("a container joining another network namespace cannot override its network, ports, hostname, hosts or DNS")
		}
		c.Spec.HostConfig.NetworkMode = "container:" + peer.ID
		c.Spec.Hostname, c.Spec.Domainname = peer.Spec.Hostname, peer.Spec.Domainname
		return nil
	}
	if len(points) <= 1 {
		for key := range points {
			name = key
		}
		requested := primaryEndpoint(points[name], c.Spec.MacAddress)
		if n, _ := e.resolveNetwork(name); n != nil && n.Name == "bridge" {
			name = "bridge"
		}
		switch name {
		case "none":
			if len(c.Spec.requestedPorts()) > 0 || len(points) > 0 {
				return fmt.Errorf("network none cannot be combined with ports or project networks")
			}
			return nil
		case "", "default", "bridge":
			if !c.sharedGuest() && c.Backend != "native" {
				if ep := requested; ep != nil && (ep.MacAddress != "" || len(ep.Aliases) > 0 || ep.IPAMConfig != nil && (ep.IPAMConfig.IPv4Address != "" || ep.IPAMConfig.IPv6Address != "")) {
					return fmt.Errorf("dedicated static addresses and aliases require a project bridge")
				}
				c.DefaultNAT = c.supportsWorkloadControls()
				return nil
			}
			c.DefaultNAT = c.Backend == "native"
			name = "bridge"
		}
		ep, err := e.allocateEndpoint(name, requested)
		if err == nil {
			c.RequestedAddresses, c.MacAddress = ep.IPAMConfig, ep.MacAddress
			c.NetworkID, c.IPAddress, c.IPv6Address, c.Aliases = ep.NetworkID, ep.IPAddress, ep.IPv6Address, ep.Aliases
		}
		return err
	}
	if name == "none" {
		return fmt.Errorf("network none cannot be combined with project networks")
	}
	names := make([]string, 0, len(points))
	for k := range points {
		names = append(names, k)
	}
	sort.Strings(names)
	// Give the requested primary network the default route. Compose may use its ID.
	primary, err := e.resolveNetwork(name)
	if err != nil && !errors.Is(err, errNetworkMissing) {
		return err
	}
	if primary != nil {
		for i, k := range names {
			if n, _ := e.resolveNetwork(k); n == primary {
				names[0], names[i] = names[i], names[0]
				break
			}
		}
	}
	var seen []*projectNetwork
	for i, key := range names {
		requested := points[key]
		if i == 0 {
			requested = primaryEndpoint(requested, c.Spec.MacAddress)
		}
		ep, err := e.allocateEndpoint(key, requested)
		if err != nil {
			return err
		}
		if !c.sharedGuest() && e.networks[ep.NetworkID].Name == "bridge" {
			return fmt.Errorf("dedicated interfaces require named project bridges")
		}
		subnet := e.networks[ep.NetworkID]
		for _, p := range seen {
			if p.overlaps(subnet) {
				return fmt.Errorf("project networks have overlapping subnets")
			}
		}
		seen = append(seen, subnet)
		if i == 0 {
			c.RequestedAddresses, c.MacAddress = ep.IPAMConfig, ep.MacAddress
			c.NetworkID, c.IPAddress, c.IPv6Address, c.Aliases = ep.NetworkID, ep.IPAddress, ep.IPv6Address, ep.Aliases
		} else {
			c.AdditionalNetworks = append(c.AdditionalNetworks, ep)
		}
	}
	return nil
}

func (c *container) endpoints() []endpoint {
	if c.NetworkID == "" {
		return nil
	}
	return append([]endpoint{{MacAddress: c.MacAddress, IPAMConfig: c.RequestedAddresses, NetworkID: c.NetworkID, IPAddress: c.IPAddress, IPv6Address: c.IPv6Address, Aliases: c.Aliases}}, c.AdditionalNetworks...)
}

// Older Docker API clients supply the primary MAC in Config instead of EndpointsConfig.
func primaryEndpoint(ep *endpoint, legacy string) *endpoint {
	if legacy == "" || ep != nil && ep.MacAddress != "" {
		return ep
	}
	var result endpoint
	if ep != nil {
		result = *ep
	}
	result.MacAddress = legacy
	return &result
}

func (ep endpoint) hardwareAddress() string {
	if ep.MacAddress != "" {
		return ep.MacAddress
	}
	return shared.ProjectMAC(net.ParseIP(ep.IPAddress)).String()
}

func (ep endpoint) ipv6CIDR(n *projectNetwork) string {
	if ep.IPv6Address == "" {
		return ""
	}
	return fmt.Sprintf("%s/%d", ep.IPv6Address, n.ipv6Pool().Bits())
}

func (e *engine) allocateEndpoint(name string, requested *endpoint) (endpoint, error) {
	n, err := e.resolveNetwork(name)
	if err != nil {
		return endpoint{}, err
	}
	ep := endpoint{NetworkID: n.ID}
	if requested != nil {
		for _, alias := range requested.Aliases {
			if !validName.MatchString(alias) {
				return ep, fmt.Errorf("invalid network alias %q", alias)
			}
		}
		if requested.MacAddress != "" {
			mac, err := shared.EndpointMAC(nil, requested.MacAddress)
			if err != nil {
				return ep, err
			}
			ep.MacAddress = mac.String()
		}
		ep.Aliases = requested.Aliases
		ep.IPAMConfig = requested.IPAMConfig
	}
	used := map[string]bool{}
	for _, other := range e.containers {
		for _, p := range other.endpoints() {
			if p.NetworkID == n.ID {
				if ep.MacAddress != "" && ep.MacAddress == p.hardwareAddress() {
					return ep, fmt.Errorf("MAC address %s is already allocated on %s", ep.MacAddress, n.Name)
				}
				// A custom address can occupy a future IP-derived default.
				if ep.MacAddress == "" && strings.HasPrefix(p.MacAddress, "02:cd:") {
					mac, err := net.ParseMAC(p.MacAddress)
					if err == nil {
						used[net.IP(mac[2:]).String()] = true
					}
				}
				used[p.IPAddress] = true
				used[p.IPv6Address] = true
			}
		}
	}
	var v4, v6 string
	if requested != nil && requested.IPAMConfig != nil {
		v4, v6 = requested.IPAMConfig.IPv4Address, requested.IPAMConfig.IPv6Address
	}
	ep.IPAddress, err = n.IPAM.Config[0].allocate(v4, used)
	if err != nil {
		return ep, err
	}
	if n.EnableIPv6 {
		ep.IPv6Address, err = n.IPAM.Config[1].allocate(v6, used)
	} else if v6 != "" {
		err = fmt.Errorf("network %s has IPv6 disabled", n.Name)
	}
	return ep, err
}

func (e *engine) updateHosts(c *container) error {
	for _, p := range c.endpoints() {
		if n := e.networks[p.NetworkID]; n != nil {
			if err := e.writeHosts(n); err != nil {
				return err
			}
		}
	}
	return nil
}

// Default bridge names are private to explicit link recipients.
func (e *engine) updatePeerHosts(c *container) error {
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil {
			if n.Name == "bridge" {
				for _, peer := range e.containers {
					for _, link := range peer.BridgeLinks {
						if link.TargetID == c.ID {
							if err := e.writeContainerHosts(peer); err != nil {
								return err
							}
							break
						}
					}
				}
				continue
			}
			if err := e.writeHosts(n); err != nil {
				return err
			}
		}
	}
	return nil
}

func (e *engine) writeHosts(n *projectNetwork) error {
	if err := os.MkdirAll(filepath.Join(e.root, "networks", n.ID), 0755); err != nil {
		return err
	}
	for _, c := range e.containers {

		for _, ep := range c.endpoints() {
			if ep.NetworkID == n.ID {
				if err := e.writeContainerHosts(c); err != nil {
					return err
				}
				break
			}
		}
	}
	return nil
}

func (e *engine) writeContainerHosts(c *container) error {
	ids := map[string]bool{}
	var self string
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil {
			if n.Name == "bridge" {
				self = ep.IPAddress + " " + c.ID[:12] + " " + c.Name
			} else {
				ids[n.ID] = true
			}
		}
	}
	rows := e.hostRows(ids)
	if gateway := e.bridgeGateway6(c); gateway != "" {
		rows = append(rows, gateway+" host.docker.internal")
	}
	if host := c.Spec.Hostname; host != "" && (host != c.ID[:12] || c.Spec.Domainname != "") {
		ip := c.IPAddress
		if ip == "" && c.DefaultNAT {
			ip = "127.0.1.1"
		}
		if ip != "" {
			names := host
			if c.Spec.Domainname != "" {
				names = host + "." + c.Spec.Domainname + " " + host
			}
			rows = append([]string{ip + " " + names}, rows...)
		}
	}
	if name := c.Spec.Labels[machineLabel]; validName.MatchString(name) && c.Name == "codeyard-machine-"+name {
		rows = append(rows, "127.0.1.1 "+name)
	}
	if self != "" {
		rows = append(rows, self)
		rows = append(rows, e.bridgeLinkRows(c)...)
	}
	dir := e.path(c, "dns")
	if c.sharedGuest() {
		dir = filepath.Join(e.guestRoot(c), "dns")
	}
	if c.Backend == "native" {
		var gateway string
		if c.Spec.HostConfig.NetworkMode != "none" {
			gateway = nativeHostAddress()
			if gateway != "" && len(c.endpoints()) > 0 {
				rows = append(rows, gateway+" host.docker.internal")
			}
		}
		extra, err := shared.ExtraHostRows(c.Spec.HostConfig.ExtraHosts, gateway)
		if err != nil {
			return err
		}
		// runc bind-mounts this inode read-only; keep it stable across peer changes.
		if err := os.MkdirAll(dir, 0755); err != nil {
			return err
		}
		f, err := os.OpenFile(filepath.Join(dir, "hosts"), os.O_WRONLY|os.O_CREATE|syscall.O_NOFOLLOW, 0644)
		if err != nil {
			return err
		}
		defer f.Close()
		body := []byte(extra + "127.0.0.1 localhost\n::1 localhost\n" + strings.Join(rows, "\n") + "\n")
		if _, err = f.WriteAt(body, 0); err != nil {
			return err
		}
		return f.Truncate(int64(len(body)))
	}
	return writeHostsFile(dir, rows)
}

func (e *engine) hostRows(ids map[string]bool) []string {
	var rows []string
	for _, c := range e.containers {
		if c.Status != "running" {
			continue
		}
		for _, ep := range c.endpoints() {
			if ids[ep.NetworkID] {
				names := append([]string{c.Name, c.ID[:12]}, ep.Aliases...)
				svc, project := c.Spec.Labels["com.docker.compose.service"], c.Spec.Labels["com.docker.compose.project"]
				if validName.MatchString(svc) && validName.MatchString(project) {
					names = append(names, svc+"."+project+".codeyard")
				}
				rows = append(rows, ep.IPAddress+" "+strings.Join(names, " "))
				if ep.IPv6Address != "" {
					rows = append(rows, ep.IPv6Address+" "+strings.Join(names, " "))
				}
			}
		}
	}
	sort.Strings(rows)
	return rows
}

func writeHostsFile(dir string, rows []string) error {
	if err := os.MkdirAll(dir, 0755); err != nil {
		return err
	}
	if err := os.Chmod(dir, 0755); err != nil {
		return err
	}
	file, err := os.CreateTemp(dir, ".hosts-")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	if err := file.Chmod(0644); err != nil {
		file.Close()
		return err
	}
	_, err = fmt.Fprintln(file, "127.0.0.1 localhost\n::1 localhost\n"+strings.Join(rows, "\n"))
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return err
	}
	return os.Rename(file.Name(), filepath.Join(dir, "hosts"))
}

type ethernetPort struct {
	file *os.File
	tag  uint16
}

type projectTrunk struct {
	switchMu *sync.Mutex
	id       string
	file     *os.File
	networks map[uint16]*projectNetwork
	next     uint16
}

// Never reuse a tag during this VM's lifetime. Queued frames from a removed
// endpoint cannot be delivered to a network attached later.
func (t *projectTrunk) reserve() (uint16, error) {
	if t.next == 4094 {
		return 0, fmt.Errorf("project interface tag space exhausted; restart the container")
	}
	t.next++
	return t.next, nil
}
func (t *projectTrunk) tag(n *projectNetwork) uint16 {
	t.switchMu.Lock()
	defer t.switchMu.Unlock()
	return n.ports[t.id].tag
}
func (t *projectTrunk) attach(n *projectNetwork, tag uint16) {
	t.switchMu.Lock()
	defer t.switchMu.Unlock()
	if n.ports == nil {
		n.ports = make(map[string]ethernetPort)
		n.macs = make(map[string]string)
	}
	n.ports[t.id] = ethernetPort{t.file, tag}
	t.networks[tag] = n
}
func (t *projectTrunk) detach(n *projectNetwork) {
	t.switchMu.Lock()
	defer t.switchMu.Unlock()
	t.detachLocked(n)
}
func (t *projectTrunk) detachLocked(n *projectNetwork) {
	delete(t.networks, n.ports[t.id].tag)
	delete(n.ports, t.id)
	for mac, owner := range n.macs {
		if owner == t.id {
			delete(n.macs, mac)
		}
	}
}

// Forwarding uses its own lock so VM boots and disk preparation cannot stall
// traffic between existing workloads.
func (e *engine) newProjectTrunk(id string) (*projectTrunk, *os.File, error) {
	syscall.ForkLock.RLock()
	pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_DGRAM, 0)
	if err == nil {
		unix.CloseOnExec(pair[0])
		unix.CloseOnExec(pair[1])
		err = unix.SetNonblock(pair[0], true)
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return nil, nil, err
	}
	host := os.NewFile(uintptr(pair[0]), "project switch")
	guest := os.NewFile(uintptr(pair[1]), "VM Ethernet")
	t := &projectTrunk{switchMu: &e.switchMu, id: id, file: host, networks: make(map[uint16]*projectNetwork)}
	go func() {
		buf := make([]byte, 65536)
		for {
			count, err := t.file.Read(buf)
			if err != nil {
				return
			}
			if count < 18 || binary.BigEndian.Uint16(buf[12:14]) != 0x8100 {
				continue
			}
			tag := binary.BigEndian.Uint16(buf[14:16]) & 0xfff
			dest, src := net.HardwareAddr(buf[:6]).String(), net.HardwareAddr(buf[6:12]).String()
			t.switchMu.Lock()
			if n := t.networks[tag]; n != nil && !n.isolatePeers() {
				n.macs[src] = t.id
				destination := n.macs[dest]
				for id, port := range n.ports {
					if id == t.id || destination != "" && destination != id && buf[0]&1 == 0 {
						continue
					}
					binary.BigEndian.PutUint16(buf[14:16], port.tag)
					_, _ = unix.SendmsgN(int(port.file.Fd()), buf[:count], nil, nil, unix.MSG_DONTWAIT)
				}
			}
			t.switchMu.Unlock()
		}
	}()
	return t, guest, nil
}

func (t *projectTrunk) close() {
	t.switchMu.Lock()
	defer t.switchMu.Unlock()
	for _, n := range t.networks {
		t.detachLocked(n)
	}
	unix.Shutdown(int(t.file.Fd()), unix.SHUT_RDWR)
	t.file.Close()
}

func (e *engine) wire(c *container, cmd *exec.Cmd) (func(), error) {
	t, guest, err := e.newProjectTrunk(c.ID)
	if err != nil {
		return nil, err
	}
	cmd.ExtraFiles = append(cmd.ExtraFiles, guest)
	closePort := func() {
		t.close()
		c.trunk = nil
	}
	c.trunk = t
	var attachments []shared.Attachment
	for _, ep := range c.endpoints() {
		n := e.networks[ep.NetworkID]
		tag, err := t.reserve()
		if n == nil || err != nil {
			closePort()
			guest.Close()
			return nil, fmt.Errorf("cannot wire project network")
		}
		t.attach(n, tag)
		prefix, _ := n.pool()
		attachments = append(attachments, shared.Attachment{MacAddress: ep.MacAddress, MTU: n.mtu(), Internal: n.Internal, IPv6CIDR: ep.ipv6CIDR(n), Address: ep.IPAddress, Prefix: prefix.Bits(), Tag: tag})
	}
	if err := e.writeContainerHosts(c); err != nil {
		closePort()
		guest.Close()
		return nil, err
	}
	config, err := json.Marshal(attachments)
	if err != nil {
		closePort()
		guest.Close()
		return nil, err
	}
	cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_PROJECT_PORTS="+string(config), "CODEYARD_RUNTIME_HOSTS="+e.path(c, "dns"))
	if runtime.GOOS == "linux" {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_PROJECT_NAT="+qemuProjectNAT.String())
	}

	return closePort, nil
}

func (e *engine) loadNetworks() error {
	dir := filepath.Join(e.root, "networks")
	if err := os.MkdirAll(dir, 0755); err != nil {
		return err
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	e.networks = make(map[string]*projectNetwork)
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, entry.Name(), "network.json"))
		if err != nil {
			return err
		}
		var n projectNetwork
		if err := json.NewDecoder(bytes.NewReader(data)).Decode(&n); err != nil {
			return err
		}
		if n.Created.IsZero() {
			// Older versions wrote network.json when creating the network.
			info, err := os.Stat(filepath.Join(dir, entry.Name(), "network.json"))
			if err != nil {
				return err
			}
			n.Created = info.ModTime().UTC()
		}
		if n.ID != entry.Name() {
			return fmt.Errorf("invalid network record")
		}
		if err := n.configurePool(n.IPAM.Config); err != nil {
			return err
		}
		e.networks[n.ID] = &n
		if err := e.writeHosts(&n); err != nil {
			return err
		}
	}
	if e.network("bridge") == nil {
		n := &projectNetwork{Created: time.Now().UTC(), ID: digestName("codeyard default bridge"), Name: "bridge", Driver: "bridge", Scope: "local"}
		if err := n.configurePool(nil); err != nil {
			return err
		}
		if err := e.writeHosts(n); err != nil {
			return err
		}
		if err := atomicJSON(filepath.Join(dir, n.ID, "network.json"), n); err != nil {
			return err
		}
		e.networks[n.ID] = n
	}
	return nil
}
