package shared

import "os"

// Paths, names and link targets are byte strings in the guest filesystem.
type BrowseRequest struct {
	Operation string
	Path      []byte
	Offset    int64
	Count     int
}

const MaxBrowseRead = 512 << 10

type BrowseEntry struct {
	Name    []byte
	Mode    os.FileMode
	Size    int64
	MtimeNS int64
	Inode   uint64
}

type BrowseReply struct {
	Entries []BrowseEntry `json:",omitempty"`
	Data    []byte        `json:",omitempty"`
	Next    int64         `json:",omitempty"`
	EOF     bool          `json:",omitempty"`
	Errno   int           `json:",omitempty"`
}
