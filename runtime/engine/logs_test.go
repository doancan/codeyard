package main

import (
	"bytes"
	"encoding/binary"
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestLogRecoveryWithLegacyFrames(t *testing.T) {
	path := filepath.Join(t.TempDir(), "log")
	frame := func(s string) []byte {
		b := make([]byte, 8, 8+len(s))
		b[0] = 1
		binary.BigEndian.PutUint32(b[4:], uint32(len(s)))
		return append(b, s...)
	}
	legacy := frame("old\n")
	if err := os.WriteFile(path, legacy, 0600); err != nil {
		t.Fatal(err)
	}
	l, err := openLog(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := l.appendFrame(frame("new\n")); err != nil {
		t.Fatal(err)
	}
	end := l.end
	if err := l.appendFrame(frame("incomplete\n")); err != nil {
		t.Fatal(err)
	}
	l.Close()
	if err := os.Truncate(path, end+9); err != nil {
		t.Fatal(err)
	}
	l, err = openLog(path)
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	if err := l.appendFrame(frame("next\n")); err != nil {
		t.Fatal(err)
	}
	all, err := io.ReadAll(io.NewSectionReader(l.raw, 0, l.end))
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(all, bytes.Join([][]byte{legacy, frame("new\n"), frame("next\n")}, nil)) {
		t.Fatalf("recovered log %q", all)
	}
	v := logView{logOptions: logOptions{stdout: true, since: time.Unix(1, 0)}}
	var out bytes.Buffer
	if err := v.scan(l.raw, l.times, l.end, &out); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(out.Bytes(), append(frame("new\n"), frame("next\n")...)) {
		t.Fatalf("time-filtered log %q", out.Bytes())
	}
}
