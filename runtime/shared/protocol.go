// Package shared defines messages for the experimental ephemeral Alpine runner.
package shared

import (
	"math"
	"time"
)

type NFSVolume struct {
	Device, Options   string
	ReadOnly, NoAtime bool
}

type Volume struct {
	NFS          *NFSVolume `json:",omitempty"`
	DiskBind     bool       `json:",omitempty"`
	SSHAgent     bool       `json:",omitempty"`
	BindFile     bool       `json:",omitempty"`
	Subpath      string     `json:",omitempty"`
	NoCopy       bool       `json:",omitempty"`
	Name, Target string
	Slot         int  `json:",omitempty"`
	Bind         bool `json:",omitempty"`
	ReadOnly     bool
}

type Sample struct {
	CPU, System, Memory, Limit, Pids uint64
	OnlineCPUs                       int
	Time                             int64
}

type Exec struct {
	ID                                                       string
	Cmd, Env                                                 []string
	WorkingDir, User                                         string
	Tty, AttachStdin, AttachStdout, AttachStderr, Privileged bool
	ConsoleSize                                              [2]uint16
}
type Input struct {
	Data []byte
	EOF  bool
}
type Attachment struct {
	MacAddress                string `json:",omitempty"`
	OmitBridgeIPv4            bool   `json:",omitempty"`
	IsolatePeers              bool   `json:",omitempty"`
	MTU                       int    `json:",omitempty"`
	Internal                  bool   `json:",omitempty"`
	IPv6CIDR                  string `json:",omitempty"`
	Tag                       uint16 `json:",omitempty"`
	Network, Address, Gateway string
	Prefix                    int
}

// CPUQuota converts Docker nanocpus to microseconds per 100 ms period.
func CPUQuota(nanoCPUs int64) int64 { return nanoCPUs / 10_000 }

// CPUWeight maps cgroup v1 shares to the cgroup v2 scheduler weight.
func CPUWeight(shares int64) int64 {
	if shares == 0 {
		return 0
	}
	logShares := math.Log2(float64(shares))
	weight := math.Pow(10, (logShares*logShares+125*logShares)/612-7.0/34)
	// Round away floating-point noise before taking the upper integer weight.
	return int64(math.Ceil(math.Round(weight*1e9) / 1e9))
}

type Control struct {
	Size       [2]uint16
	Columns    []string    `json:",omitempty"`
	CPUWeight  int64       `json:",omitempty"`
	CPUQuota   int64       `json:",omitempty"`
	Signal     int         `json:",omitempty"`
	NoEgress   bool        `json:",omitempty"`
	Last       bool        `json:",omitempty"`
	Attachment *Attachment `json:",omitempty"`
	Action     string
	Memory     int64
	PidsLimit  *int64 `json:",omitempty"`
}
type Change struct {
	Path string
	Kind int
}
type UDPSocket struct {
	Wildcard  bool `json:",omitempty"`
	IPv6      bool `json:",omitempty"`
	Port      uint16
	Inode     uint64
	Connected bool `json:",omitempty"`
}
type WildcardTCP struct {
	Port uint16
	IPv6 bool `json:",omitempty"`
}
type ControlReply struct {
	WildcardTCP   []WildcardTCP `json:",omitempty"`
	ListeningTCP6 []uint16      `json:",omitempty"`
	UDPSockets    []UDPSocket   `json:",omitempty"`
	ListeningTCP  []uint16      `json:",omitempty"`
	Changes       []Change
	Error         string
	Processes     [][]string
}

// ArchivePutOwned extracts the numeric ownership recorded in each tar header.
const ArchivePutOwned = "PUT-OWNED"

type Archive struct{ Method, Path string }

type Probe struct {
	Cmd     []string
	Timeout time.Duration
}
type ProbeResult struct {
	ExitCode int
	Output   string
}
type DNSConfig struct {
	DNS        []string `json:"Dns,omitempty"`
	DNSSearch  []string `json:"DnsSearch,omitempty"`
	DNSOptions []string `json:"DnsOptions,omitempty"`
}

func (d DNSConfig) Configured() bool {
	return len(d.DNS)+len(d.DNSSearch)+len(d.DNSOptions) > 0
}

type Tmpfs struct {
	Target  string
	Options []string
}
type Request struct {
	Tty                  bool `json:",omitempty"`
	ConsoleSize          [2]uint16
	StdinID              string   `json:",omitempty"`
	AttachInput          bool     `json:",omitempty"`
	HostLoopback         bool     `json:",omitempty"`
	BridgeGateway6       string   `json:",omitempty"`
	BridgeLoopback       bool     `json:",omitempty"`
	HostLoopbackTunnel   bool     `json:",omitempty"`
	HostNetwork          bool     `json:",omitempty"`
	ForwardWildcard      bool     `json:",omitempty"`
	ForwardIPv6          bool     `json:",omitempty"`
	NetworkPeer          string   `json:",omitempty"`
	MissingPeerHosts     bool     `json:",omitempty"`
	HostsOwner           string   `json:",omitempty"`
	ExtraHosts           []string `json:",omitempty"`
	OmitBridgeIPv4       bool     `json:",omitempty"`
	IsolatePeers         bool     `json:",omitempty"`
	ProjectMTU           int      `json:",omitempty"`
	ReportPrepared       bool     `json:",omitempty"`
	Tmpfs                []Tmpfs  `json:",omitempty"`
	CapDrop              []string `json:",omitempty"`
	ReadonlyRootfs       bool     `json:",omitempty"`
	CPUWeight            int64    `json:",omitempty"`
	CPUQuota             int64    `json:",omitempty"`
	Hostname, Domainname string
	DNSConfig
	Internal           bool         `json:",omitempty"`
	MacAddress         string       `json:",omitempty"`
	ProjectTag         uint16       `json:",omitempty"`
	IPv6CIDR           string       `json:",omitempty"`
	SeedVolume         *Volume      `json:",omitempty"`
	Probe              *Probe       `json:",omitempty"`
	ServiceIP          string       `json:",omitempty"`
	Archive            *Archive     `json:",omitempty"`
	HostGateway        string       `json:",omitempty"`
	Export             bool         `json:",omitempty"`
	Prefix             int          `json:",omitempty"`
	Gateway            string       `json:",omitempty"`
	UDP                bool         `json:",omitempty"`
	Control            *Control     `json:",omitempty"`
	Memory             int64        `json:",omitempty"`
	PidsLimit          *int64       `json:",omitempty"`
	ShmSize            int64        `json:",omitempty"`
	AdditionalNetworks []Attachment `json:",omitempty"`
	ProjectDNS         bool         `json:",omitempty"`
	Exec               *Exec        `json:",omitempty"`
	Resize             string       `json:",omitempty"`
	Size               [2]uint16    `json:",omitempty"`
	Stats              []string     `json:",omitempty"`
	User               string       `json:",omitempty"`
	ID                 string       `json:",omitempty"`
	Forward            uint16       `json:",omitempty"`
	Network            string       `json:",omitempty"`
	Address            string       `json:",omitempty"`
	RootID             string       `json:",omitempty"`
	Volumes            []Volume     `json:",omitempty"`
	Image              string       `json:",omitempty"`
	Args               []string
	Env                []string `json:",omitempty"`
	WorkingDir         string   `json:",omitempty"`
	Ping               bool
}

type Event struct {
	VMCPUs              int    `json:",omitempty"`
	VMMemoryBytes       uint64 `json:",omitempty"`
	SupportsHostNetwork bool   `json:",omitempty"`
	SupportsNetworkPeer bool   `json:",omitempty"`
	SupportsPrepared    bool   `json:",omitempty"`
	HostGateway         string `json:",omitempty"`
	Stream              string
	Data                []byte
	Code                int
}

type Signal struct{ Kill bool }
