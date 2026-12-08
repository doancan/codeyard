package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"time"
)

// Keep Docker's byte-addressed frame file intact for attachments and the editor.
// The sidecar maps frame offsets to capture times, including after a restart.
type timedLog struct {
	raw, times    *os.File
	end, indexEnd int64
}

const timeEntrySize = 16

func openLog(path string) (*timedLog, error) {
	raw, err := os.OpenFile(path, os.O_RDWR|os.O_CREATE|os.O_APPEND, 0600)
	if err != nil {
		return nil, err
	}
	end, err := raw.Seek(0, io.SeekEnd)
	if err != nil {
		raw.Close()
		return nil, err
	}
	times, err := os.OpenFile(path+".times", os.O_RDWR|os.O_CREATE, 0600)
	if err != nil {
		raw.Close()
		return nil, err
	}
	l := &timedLog{raw: raw, times: times, end: end}
	if err := l.resumeIndex(); err != nil {
		l.Close()
		return nil, err
	}
	return l, nil
}

func (l *timedLog) resumeIndex() error {
	size, err := l.times.Seek(0, io.SeekEnd)
	if err != nil {
		return err
	}
	aligned := size - size%timeEntrySize
	var record [timeEntrySize]byte
	for aligned > 0 {
		if _, err := l.times.ReadAt(record[:], aligned-timeEntrySize); err != nil {
			return err
		}
		offset := binary.BigEndian.Uint64(record[:8])
		if offset < uint64(l.end) {
			var header [8]byte
			n, err := l.raw.ReadAt(header[:], int64(offset))
			if err != nil && err != io.EOF {
				return err
			}
			if n == len(header) && int64(binary.BigEndian.Uint32(header[4:])) <= l.end-int64(offset)-8 {
				break
			}
			if err := l.raw.Truncate(int64(offset)); err != nil {
				return err
			}
			l.end = int64(offset)
		}
		aligned -= timeEntrySize
	}
	if aligned != size {
		if err := l.times.Truncate(aligned); err != nil {
			return err
		}
	}
	l.indexEnd = aligned
	return nil
}
func (l *timedLog) Close() { l.raw.Close(); l.times.Close() }
func (l *timedLog) appendFrame(frame []byte) error {
	var entry [timeEntrySize]byte
	binary.BigEndian.PutUint64(entry[:8], uint64(l.end))
	binary.BigEndian.PutUint64(entry[8:], uint64(time.Now().UnixNano()))
	if _, err := l.times.WriteAt(entry[:], l.indexEnd); err != nil {
		return errors.Join(err, l.times.Truncate(l.indexEnd))
	}
	if _, err := l.raw.Write(frame); err != nil {
		return errors.Join(err, l.raw.Truncate(l.end), l.times.Truncate(l.indexEnd))
	}
	l.indexEnd += timeEntrySize
	l.end += int64(len(frame))
	return nil
}

type logOptions struct {
	tail                               int
	stdout, stderr, follow, timestamps bool
	since, until                       time.Time
}

func parseLogOptions(q url.Values) (logOptions, error) {
	both := !q.Has("stdout") && !q.Has("stderr")
	o := logOptions{tail: -1, stdout: both, stderr: both}
	for key, dst := range map[string]*bool{"stdout": &o.stdout, "stderr": &o.stderr, "follow": &o.follow, "timestamps": &o.timestamps} {
		if q.Has(key) {
			v, err := strconv.ParseBool(q.Get(key))
			if err != nil {
				return o, fmt.Errorf("invalid %s", key)
			}
			*dst = v
		}
	}
	if tail := q.Get("tail"); tail != "" && tail != "all" {
		v, err := strconv.Atoi(tail)
		if err != nil {
			return o, fmt.Errorf("invalid tail")
		}
		o.tail = max(v, -1)
	}
	for key, dst := range map[string]*time.Time{"since": &o.since, "until": &o.until} {
		value := q.Get(key)
		if value != "" && value != "0" {
			v, err := eventTime(value)
			if err != nil {
				return o, err
			}
			*dst = v
		}
	}
	return o, nil
}
func (o logOptions) filtered() bool {
	return o.tail >= 0 || o.timestamps || !o.since.IsZero() || !o.until.IsZero() || !o.stdout || !o.stderr
}

type logView struct {
	tty bool
	logOptions
	offset, index int64
	open, show    [3]bool
	lines, skip   int64
}

// Read complete frames up to the snapshot boundary. Lines may span several
// writes, and a single write may contain several lines on the same stream.
func (v *logView) scan(raw, times *os.File, limit int64, out io.Writer) error {
	reader := bufio.NewReader(io.NewSectionReader(raw, v.offset, limit-v.offset))
	var header [8]byte
	var block [32 << 10]byte
	for limit-v.offset >= 8 {
		if _, err := io.ReadFull(reader, header[:]); err != nil {
			return err
		}
		size := int64(binary.BigEndian.Uint32(header[4:]))
		if size > limit-v.offset-8 {
			break
		}
		stream := header[0]
		if stream != 1 && stream != 2 {
			return fmt.Errorf("invalid log stream %d", stream)
		}
		var stamp time.Time
		if times != nil {
			var entry [timeEntrySize]byte
			n, err := times.ReadAt(entry[:], v.index)
			if err != nil && err != io.EOF {
				return err
			}
			if n == len(entry) && int64(binary.BigEndian.Uint64(entry[:8])) == v.offset {
				stamp = time.Unix(0, int64(binary.BigEndian.Uint64(entry[8:]))).UTC()
				v.index += timeEntrySize
			}
		}
		v.offset += 8 + size
		for size > 0 {
			part := block[:min(size, int64(len(block)))]
			if _, err := io.ReadFull(reader, part); err != nil {
				return err
			}
			size -= int64(len(part))
			for len(part) > 0 {
				line, rest, ended := bytes.Cut(part, []byte{'\n'})
				if ended {
					line = part[:len(line)+1]
				}
				start := !v.open[stream]
				if start {
					selected := (stream == 1 && v.stdout || stream == 2 && v.stderr) &&
						(v.since.IsZero() || !stamp.Before(v.since)) &&
						(v.until.IsZero() || !stamp.IsZero() && !stamp.After(v.until))
					if selected {
						v.lines++
					}
					v.show[stream] = selected && v.lines > v.skip
				}
				if out != nil && v.show[stream] {
					var prefix string
					if start && v.timestamps && !stamp.IsZero() {
						prefix = stamp.Format("2006-01-02T15:04:05.000000000Z") + " "
					}
					var frame [8]byte
					frame[0] = stream
					binary.BigEndian.PutUint32(frame[4:], uint32(len(prefix)+len(line)))
					if !v.tty {
						if _, err := out.Write(frame[:]); err != nil {
							return err
						}
					}
					if prefix != "" {
						if _, err := io.WriteString(out, prefix); err != nil {
							return err
						}
					}
					if _, err := out.Write(line); err != nil {
						return err
					}
				}
				v.open[stream] = !ended
				part = rest
			}
		}
	}
	return nil
}

func (e *engine) filteredLogs(c *container, w http.ResponseWriter, ctx context.Context, o logOptions) error {
	path := e.path(c, "log")
	raw, err := os.Open(path)
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	defer raw.Close()
	times, err := os.Open(path + ".times")
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	if times != nil {
		defer times.Close()
	}
	var deadline <-chan time.Time
	if !o.until.IsZero() && o.follow {
		timer := time.NewTimer(time.Until(o.until))
		defer timer.Stop()
		deadline = timer.C
	}
	v := logView{logOptions: o, tty: c.Spec.Tty}
	first := true
	for {
		e.mu.Lock()
		changed, ended := c.changed, c.Status == "exited" && c.retry == nil
		e.mu.Unlock()
		info, err := raw.Stat()
		if err != nil {
			return err
		}
		if first && o.tail >= 0 {
			count := v
			if err := count.scan(raw, times, info.Size(), nil); err != nil {
				return err
			}
			v.skip = max(0, count.lines-int64(o.tail))
		}
		first = false
		if err := v.scan(raw, times, info.Size(), w); err != nil {
			return err
		}
		w.(http.Flusher).Flush()
		if !o.follow || ended || !o.until.IsZero() && !time.Now().Before(o.until) {
			return nil
		}
		select {
		case <-ctx.Done():
			return nil
		case <-deadline:
			return nil
		case <-changed:
		}
	}
}
