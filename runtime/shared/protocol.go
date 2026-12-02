// Package shared defines messages for the experimental ephemeral Alpine runner.
package shared

type Volume struct {
	Name, Target string
	Slot         int  `json:",omitempty"`
	Bind         bool `json:",omitempty"`
	ReadOnly     bool
}

type Sample struct {
	CPU, System, Memory, Limit, Pids uint64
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
type Attachment struct{ Network, Address string }
type Request struct {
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
	Stream string
	Data   []byte
	Code   int
}

type Signal struct{ Kill bool }
