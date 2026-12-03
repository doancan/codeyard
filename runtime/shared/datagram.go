package shared

import (
	"encoding/binary"
	"io"
	"net"
	"time"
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

func RelayDatagrams(peer net.Conn, input io.Reader, output io.Writer) error {
	go func() {
		defer peer.Close()
		buf := make([]byte, 65507)
		for {
			n, err := ReadDatagram(input, buf)
			if err != nil {
				return
			}
			if _, err = peer.Write(buf[:n]); err != nil {
				return
			}
		}
	}()
	buf := make([]byte, 65507)
	for {
		peer.SetReadDeadline(time.Now().Add(time.Minute))
		n, err := peer.Read(buf)
		if err != nil {
			return err
		}
		if err = WriteDatagram(output, buf[:n]); err != nil {
			return err
		}
	}
}
