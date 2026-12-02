package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"syscall"
)

type volume struct {
	Name, Driver, Scope, Mountpoint string
	Labels                          map[string]string
}

func (e *engine) resource(w http.ResponseWriter, r *http.Request, path string) {
	e.mu.Lock()
	defer e.mu.Unlock()
	network := strings.HasPrefix(path, "/networks")
	base := "volumes"
	if network {
		base = "networks"
	}
	id := strings.TrimPrefix(strings.TrimPrefix(path, "/"+base), "/")
	if r.Method == "POST" && id == "create" {
		var request struct {
			IPAM struct {
				Driver  string
				Config  []json.RawMessage
				Options map[string]string
			}
			DriverOpts           map[string]string
			Name, Driver         string
			Labels               map[string]string
			Internal, EnableIPv6 bool
			Options              map[string]string
		}
		if err := decode(r, &request); err != nil {
			problem(w, 400, err)
			return
		}
		if !validName.MatchString(request.Name) {
			problem(w, 400, "invalid resource name")
			return
		}
		if network {
			if len(request.IPAM.Config) > 0 || len(request.IPAM.Options) > 0 || request.IPAM.Driver != "" && request.IPAM.Driver != "default" {
				problem(w, 400, "custom IPAM is unsupported")
				return
			}
			if request.Driver != "" && request.Driver != "bridge" || request.Internal || request.EnableIPv6 || len(request.Options) > 0 {
				problem(w, 400, "unsupported network configuration")
				return
			}
			if e.network(request.Name) != nil {
				problem(w, 409, "network already exists")
				return
			}
			n := &projectNetwork{ID: makeID(), Name: request.Name, Labels: request.Labels, Driver: "bridge", Scope: "local"}
			used := map[int]bool{}
			for _, peer := range e.networks {
				used[peer.Subnet] = true
			}
			for n.Subnet = 1; used[n.Subnet]; n.Subnet++ {
			}
			if n.Subnet > 255 {
				problem(w, 409, "no project subnet available")
				return
			}
			if err := e.writeHosts(n); err != nil {
				problem(w, 500, err)
				return
			}
			if err := atomicJSON(filepath.Join(e.root, "networks", n.ID, "network.json"), n); err != nil {
				problem(w, 500, err)
				return
			}
			e.networks[n.ID] = n
			reply(w, 201, object{"Id": n.ID})
			return
		}
		if len(request.DriverOpts) > 0 || request.Driver != "" && request.Driver != "local" {
			problem(w, 400, "unsupported volume driver")
			return
		}
		v := volume{request.Name, "local", "local", filepath.Join(e.root, "volumes", request.Name), request.Labels}
		if err := os.MkdirAll(v.Mountpoint, 0700); err != nil {
			problem(w, 500, err)
			return
		}
		if err := os.MkdirAll(filepath.Join(e.root, "volume-records"), 0700); err != nil {
			problem(w, 500, err)
			return
		}
		if err := atomicJSON(filepath.Join(e.root, "volume-records", v.Name+".json"), v); err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 201, v)
		return
	}
	if r.Method == "GET" && id == "" {
		if network {
			list := []*projectNetwork{}
			for _, n := range e.networks {
				if matchFilters(&container{ID: n.ID, Name: n.Name, Spec: spec{Labels: n.Labels}}, r.URL.Query().Get("filters")) {
					list = append(list, n)
				}
			}
			reply(w, 200, list)
			return
		}
		list := []volume{}
		entries, err := os.ReadDir(filepath.Join(e.root, "volume-records"))
		if err != nil && !os.IsNotExist(err) {
			problem(w, 500, err)
			return
		}
		for _, entry := range entries {
			data, err := os.ReadFile(filepath.Join(e.root, "volume-records", entry.Name()))
			if err != nil {
				problem(w, 500, err)
				return
			}
			var v volume
			if err := json.Unmarshal(data, &v); err != nil {
				problem(w, 500, err)
				return
			}
			if matchFilters(&container{Name: v.Name, Spec: spec{Labels: v.Labels}}, r.URL.Query().Get("filters")) {
				list = append(list, v)
			}
		}
		reply(w, 200, object{"Volumes": list, "Warnings": []string{}})
		return
	}
	if !validName.MatchString(id) {
		problem(w, 404, "invalid resource name")
		return
	}
	if network {
		n := e.network(id)
		if n == nil {
			problem(w, 404, "network not found")
			return
		}
		if r.Method == "GET" {
			reply(w, 200, n)
			return
		}
		if r.Method == "DELETE" {
			if n.Name == "bridge" {
				problem(w, 409, "cannot remove the default bridge")
				return
			}
			for _, c := range e.containers {
				for _, ep := range c.endpoints() {
					if ep.NetworkID == n.ID {
						problem(w, 409, "network is in use")
						return
					}
				}
			}
			if err := os.RemoveAll(filepath.Join(e.root, "networks", n.ID)); err != nil {
				problem(w, 500, err)
				return
			}
			delete(e.networks, n.ID)
			w.WriteHeader(204)
			return
		}
	} else {
		file := filepath.Join(e.root, "volume-records", id+".json")
		data, err := os.ReadFile(file)
		if err != nil {
			problem(w, 404, "volume not found")
			return
		}
		if r.Method == "GET" {
			w.Header().Set("Content-Type", "application/json")
			w.Write(data)
			return
		}
		if r.Method == "DELETE" {
			for _, c := range e.containers {
				for _, b := range c.Spec.HostConfig.Binds {
					if strings.HasPrefix(b, id+":") {
						problem(w, 409, "volume is in use")
						return
					}
				}
				for _, m := range c.Spec.HostConfig.Mounts {
					if m.Source == id {
						problem(w, 409, "volume is in use")
						return
					}
				}
			}
			lock, err := os.OpenFile(filepath.Join(e.root, "volumes", id, ".lock"), os.O_CREATE|os.O_RDWR, 0600)
			if err != nil {
				problem(w, 500, err)
				return
			}
			defer lock.Close()
			if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
				problem(w, 409, "volume is attached")
				return
			}
			if err := os.RemoveAll(filepath.Join(e.root, "volumes", id)); err != nil {
				problem(w, 500, err)
				return
			}
			if err := os.Remove(file); err != nil {
				problem(w, 500, err)
				return
			}
			w.WriteHeader(204)
			return
		}
	}
	problem(w, 501, fmt.Sprintf("unsupported %s operation", base))
}
