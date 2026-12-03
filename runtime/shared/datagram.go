package shared

import (
	"encoding/binary"
	"io"
)

// Preserve UDP packet boundaries (including empty datagrams) across a stream socket.
func WriteDatagram(w io.Writer, p []byte) error {
	if len(p) > 65507 {
		return io.ErrShortBuffer
	}
	header := [2]byte{}
	binary.BigEndian.PutUint16(header[:], uint16(len(p)))
	if _, err := w.Write(header[:]); err != nil {
		return err
	}
	_, err := w.Write(p)
	return err
}

func ReadDatagram(r io.Reader, buf []byte) (int, error) {
	header := [2]byte{}
	if _, err := io.ReadFull(r, header[:]); err != nil {
		return 0, err
	}
	n := int(binary.BigEndian.Uint16(header[:]))
	if n > len(buf) {
		return 0, io.ErrShortBuffer
	}
	return io.ReadFull(r, buf[:n])
}
