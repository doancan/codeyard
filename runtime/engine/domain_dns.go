package main

import (
	"context"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"golang.org/x/net/dns/dnsmessage"
)

type domainDNS struct {
	cancel context.CancelFunc
	port   uint16
	tcp    net.Listener
	udp    *net.UDPConn
}

func (s *domainDNS) close() {
	if s != nil {
		if s.cancel != nil {
			s.cancel()
		}
		s.tcp.Close()
		s.udp.Close()
	}
}

// Only answer for running container hostnames belonging to this store.
func (e *engine) dnsAnswer(packet []byte) []byte {
	var query dnsmessage.Message
	if err := query.Unpack(packet); err != nil || query.Response {
		return nil
	}
	response := dnsmessage.Message{Header: dnsmessage.Header{ID: query.ID, OpCode: query.OpCode, Response: true, RecursionDesired: query.RecursionDesired}}
	switch {
	case query.OpCode != 0:
		response.RCode = dnsmessage.RCodeNotImplemented
	case len(query.Questions) != 1:
		response.RCode = dnsmessage.RCodeFormatError
	default:
		q := query.Questions[0]
		response.Questions = query.Questions
		host := canonicalDomain(strings.TrimSuffix(strings.ToLower(q.Name.String()), "."))
		if q.Class != dnsmessage.ClassINET || host == "" {
			response.RCode = dnsmessage.RCodeRefused
			break
		}
		response.Authoritative = true
		matches := 0
		e.mu.Lock()
		for _, c := range e.containers {
			if c.Status == "running" && localHostname(c) == host {
				matches++
			}
		}
		e.mu.Unlock()
		switch matches {
		case 0:
			response.RCode = dnsmessage.RCodeNameError
		case 1:
			var body dnsmessage.ResourceBody
			switch q.Type {
			case dnsmessage.TypeA:
				body = &dnsmessage.AResource{A: [4]byte{127, 0, 0, 1}}
			case dnsmessage.TypeAAAA:
				body = &dnsmessage.AAAAResource{AAAA: [16]byte{15: 1}}
			}
			if body != nil {
				response.Answers = []dnsmessage.Resource{{Header: dnsmessage.ResourceHeader{Name: q.Name, Class: q.Class, Type: q.Type}, Body: body}}
			}
		default:
			response.RCode = dnsmessage.RCodeServerFailure
		}
	}
	out, _ := response.Pack()
	return out
}

func (s *domainDNS) serve(e *engine) {
	ctx, cancel := context.WithCancel(context.Background())
	s.cancel = cancel
	slots := make(chan struct{}, 64)
	go func() {
		buf := make([]byte, 65535)
		for {
			n, addr, err := s.udp.ReadFromUDP(buf)
			if err != nil {
				return
			}
			if answer := e.dnsAnswer(buf[:n]); answer != nil {
				s.udp.WriteToUDP(answer, addr)
			}
		}
	}()
	go func() {
		for {
			conn, err := s.tcp.Accept()
			if err != nil {
				return
			}
			select {
			case slots <- struct{}{}:
				go func() {
					defer func() { <-slots }()
					stop := context.AfterFunc(ctx, func() { conn.Close() })
					defer stop()
					serveDomainDNSConn(e, conn)
				}()
			default:
				conn.Close()
			}
		}
	}()
}

func serveDomainDNSConn(e *engine, conn net.Conn) {
	defer conn.Close()
	for {
		conn.SetDeadline(time.Now().Add(5 * time.Second))
		var size [2]byte
		if _, err := io.ReadFull(conn, size[:]); err != nil {
			return
		}
		packet := make([]byte, binary.BigEndian.Uint16(size[:]))
		if _, err := io.ReadFull(conn, packet); err != nil {
			return
		}
		answer := e.dnsAnswer(packet)
		if answer == nil {
			return
		}
		binary.BigEndian.PutUint16(size[:], uint16(len(answer)))
		if _, err := conn.Write(size[:]); err != nil {
			return
		}
		if _, err := conn.Write(answer); err != nil {
			return
		}
	}
}

func (d *domainRouter) configureDNS(port uint16, persist bool) error {
	var next *domainDNS
	if d.dns != nil && d.dns.port == port {
		return nil
	}
	if port != 0 {
		addr := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: int(port)}
		tcp, err := net.Listen("tcp4", addr.String())
		if err != nil {
			return err
		}
		udp, err := net.ListenUDP("udp4", addr)
		if err != nil {
			tcp.Close()
			return err
		}
		next = &domainDNS{port: port, tcp: tcp, udp: udp}
		d.engine.mu.Lock()
		_, err = openAliasCA(d.engine.root)
		d.engine.mu.Unlock()
		if err != nil {
			next.close()
			return err
		}
	}
	if persist {
		if err := atomicJSON(filepath.Join(d.engine.root, "domain-dns.json"), port); err != nil {
			next.close()
			return err
		}
	}
	d.dns.close()
	d.dns = next
	d.aliasEnabled.Store(next != nil)
	if next != nil {
		next.serve(d.engine)
	}
	d.dnsError = ""
	return nil
}

func (d *domainRouter) restoreDNS() {
	data, err := os.ReadFile(filepath.Join(d.engine.root, "domain-dns.json"))
	if os.IsNotExist(err) {
		return
	}
	var port uint16
	if err == nil {
		err = json.Unmarshal(data, &port)
	}
	if err == nil {
		err = d.configureDNS(port, false)
	}
	if err != nil {
		d.dnsError = err.Error()
	}
}

func (d *domainRouter) dnsAdmin(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case "GET":
	case "PUT":
		var port *uint16
		if err := decode(r, &port); err != nil || port == nil {
			problem(w, 400, "expected a DNS port")
			return
		}
		if err := d.configureDNS(*port, true); err != nil {
			problem(w, 409, err)
			return
		}
	default:
		problem(w, 405, "unknown method")
		return
	}
	var port uint16
	if d.dns != nil {
		port = d.dns.port
	}
	reply(w, 200, object{"Port": port, "Error": d.dnsError, "AliasCA": filepath.Join(d.engine.root, aliasCADir, "ca.pem")})
}

func domainsDNSCLI(root string, args []string) error {
	if len(args) > 0 && (args[0] == "register" || args[0] == "unregister") {
		return dnsRegistrationCLI(args)
	}
	method := "GET"
	var port uint64
	if len(args) > 0 {
		method = "PUT"
		var err error
		if args[0] != "off" {
			port, err = strconv.ParseUint(args[0], 10, 16)
		}
		if len(args) != 1 || err != nil || port == 0 && args[0] != "off" {
			return fmt.Errorf("usage: codeyard-runtime domains dns [PORT | off]")
		}
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	var result json.RawMessage
	if err := socketJSON(filepath.Join(root, "web.sock"), 10*time.Second)(method, "/domains/dns", port, &result); err != nil {
		return err
	}
	fmt.Println(string(result))
	return nil
}
