package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

type volume struct {
	Anonymous                       bool `json:",omitempty"`
	Name, Driver, Scope, Mountpoint string
	Labels, Options                 map[string]string
}

func (e *engine) networkEvent(n *projectNetwork, action, containerID string) {
	attrs := maps.Clone(n.Labels)
	if attrs == nil {
		attrs = map[string]string{}
	}
	attrs["name"], attrs["type"] = n.Name, n.Driver
	if containerID != "" {
		attrs["container"] = containerID
	}
	e.recordEvent("network", action, n.ID, attrs)
}

func (e *engine) volumeEvent(v volume, action string, extra map[string]string) {
	attrs := maps.Clone(v.Labels)
	if attrs == nil {
		attrs = map[string]string{}
	}
	attrs["driver"] = v.Driver
	maps.Copy(attrs, extra)
	e.recordEvent("volume", action, v.Name, attrs)
}

func (e *engine) readVolume(name string) (volume, error) {
	v := volume{Name: name, Driver: "local", Scope: "local", Mountpoint: filepath.Join(e.root, "volumes", name)}
	data, err := os.ReadFile(filepath.Join(e.root, "volume-records", name+".json"))
	if err == nil {
		err = json.Unmarshal(data, &v)
		if err == nil && v.Name != name {
			err = fmt.Errorf("volume record name mismatch for %s", name)
		}
	}
	return v, err
}

func (e *engine) ensureVolume(name string, labels, options map[string]string, anonymous bool) (volume, error) {
	v, err := e.readVolume(name)
	if !os.IsNotExist(err) {
		return v, err
	}
	v.Labels, v.Options = labels, options
	v.Anonymous = anonymous
	if err = os.MkdirAll(v.Mountpoint, 0700); err != nil {
		return v, err
	}
	records := filepath.Join(e.root, "volume-records")
	if err = os.MkdirAll(records, 0700); err != nil {
		return v, err
	}
	if err = atomicJSON(filepath.Join(records, name+".json"), v); err == nil {
		e.volumeEvent(v, "create", nil)
	}
	return v, err
}

func (e *engine) workloadResourceEvents(c *container, starting bool) {
	networkAction, volumeAction := "disconnect", "unmount"
	if starting {
		networkAction, volumeAction = "connect", "mount"
	}
	for _, ep := range c.endpoints() {
		if n := e.networks[ep.NetworkID]; n != nil {
			e.networkEvent(n, networkAction, c.ID)
		}
	}
	for _, m := range c.mounts() {
		if m.Type == "volume" {
			v, _ := e.readVolume(m.Source)
			e.volumeEvent(v, volumeAction, map[string]string{"container": c.ID, "destination": m.Target})
		}
	}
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
		var request resourceRequest
		if err := decode(r, &request); err != nil {
			problem(w, 400, err)
			return
		}
		anonymous := !network && request.Name == ""
		if anonymous {
			request.Name = makeID()
		}
		if !validName.MatchString(request.Name) {
			problem(w, 400, "invalid resource name")
			return
		}
		if network {
			n, status, err := e.createProjectNetwork(request, false)
			if err != nil {
				problem(w, status, err)
				return
			}
			reply(w, 201, object{"Id": n.ID})
			return
		}
		if request.Driver != "" && request.Driver != "local" {
			problem(w, 400, "unsupported volume driver")
			return
		}
		if err := validateLocalVolume(request.DriverOpts); err != nil {
			problem(w, 400, err)
			return
		}
		v, err := e.ensureVolume(request.Name, request.Labels, request.DriverOpts, anonymous)
		if err != nil {
			problem(w, 500, err)
			return
		}
		reply(w, 201, v)
		return
	}
	if r.Method == "GET" && id == "" {
		if network {
			e.listNetworks(w, r)
			return
		}
		e.listVolumes(w, r)
		return
	}
	if !network && r.Method == "POST" && id == "prune" {
		e.pruneVolumes(w, r)
		return
	}
	if network && r.Method == "POST" && id == "prune" {
		e.pruneNetworks(w, r)
		return
	}
	if network && r.Method == "POST" {
		if name, action, ok := strings.Cut(id, "/"); ok && (action == "connect" || action == "disconnect") {
			e.changeMembership(w, r, name, action)
			return
		}
	}
	if !validName.MatchString(id) {
		problem(w, 404, "invalid resource name")
		return
	}
	if network {
		n := e.requestNetwork(w, id)
		if n == nil {
			return
		}
		if r.Method == "GET" {
			reply(w, 200, e.networkDetails(n))
			return
		}
		if r.Method == "DELETE" {
			if n.Name == "bridge" {
				problem(w, 409, "cannot remove the default bridge")
				return
			}
			if e.networkInUse(n) {
				problem(w, 409, "network is in use")
				return
			}
			if err := e.removeNetwork(n); err != nil {
				problem(w, 500, err)
				return
			}
			w.WriteHeader(204)
			return
		}
	} else {
		v, err := e.readVolume(id)
		if os.IsNotExist(err) {
			info, statErr := os.Lstat(v.Mountpoint)
			if statErr == nil && info.IsDir() {
				err = nil
			}
		}
		if err != nil {
			problem(w, 404, "volume not found")
			return
		}
		if r.Method == "GET" {
			reply(w, 200, v)
			return
		}
		if r.Method == "DELETE" {
			_, err = e.removeVolume(v)
			if errors.Is(err, errVolumeBusy) {
				problem(w, 409, err)
				return
			}
			if err != nil {
				problem(w, 500, err)
				return
			}
			w.WriteHeader(204)
			return
		}

	}
	problem(w, 501, fmt.Sprintf("unsupported %s operation", base))
}

func (e *engine) listVolumes(w http.ResponseWriter, r *http.Request) {
	filters, err := parseFilters(r.URL.Query().Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	var names []*regexp.Regexp
	var wantDangling bool
	for key, values := range filters {
		switch key {
		case "name":
			names, err = compileListPatterns(values)
		case "dangling":
			if len(values) != 1 {
				err = fmt.Errorf("expected one dangling filter")
			} else {
				wantDangling, err = strconv.ParseBool(values[0])
			}
		case "driver", "label":
		default:
			err = fmt.Errorf("unknown volume filter %q", key)
		}
		if err != nil {
			problem(w, 400, err)
			return
		}
	}
	volumes, err := e.localVolumes()
	if err != nil {
		problem(w, 500, err)
		return
	}
	_, dangling := filters["dangling"]
	list := []volume{}
	for _, v := range volumes {
		if !matchesListPattern(names, v.Name) || !matchesLabels(v.Labels, filters["label"]) {
			continue
		}
		if drivers := filters["driver"]; len(drivers) > 0 && !slices.Contains(drivers, v.Driver) {
			continue
		}
		if dangling && wantDangling == e.volumeInUse(v.Name) {
			continue
		}
		list = append(list, v)
	}
	reply(w, 200, object{"Volumes": list, "Warnings": []string{}})
}

func (e *engine) requestNetwork(w http.ResponseWriter, ref string) *projectNetwork {
	n, err := e.resolveNetwork(ref)
	if err != nil {
		status := http.StatusConflict
		if errors.Is(err, errNetworkMissing) {
			status = http.StatusNotFound
		}
		problem(w, status, err)
	}
	return n
}

type resourceRequest struct {
	IPAM struct {
		Driver  string
		Config  []poolConfig
		Options map[string]string
	}
	DriverOpts                       map[string]string
	Name, Driver                     string
	Labels                           map[string]string
	Internal, EnableIPv6, Attachable bool
	EnableIPv4                       *bool
	Options                          map[string]string
}

func (e *engine) createProjectNetwork(request resourceRequest, reuse bool) (*projectNetwork, int, error) {
	if len(request.IPAM.Options) > 0 || request.IPAM.Driver != "" && request.IPAM.Driver != "default" {
		return nil, 400, errors.New("custom IPAM is unsupported")
	}
	if request.EnableIPv4 != nil && !*request.EnableIPv4 {
		return nil, 400, errors.New("project networks require IPv4")
	}
	if request.Driver != "" && request.Driver != "bridge" {
		return nil, 400, errors.New("unsupported network configuration")
	}
	for key, value := range request.Options {
		if key == gatewayModeOption {
			if value != "nat" && !(value == "isolated" && request.Internal) {
				return nil, 400, fmt.Errorf("bridge IPv4 gateway mode must be nat, or isolated on an internal network")
			}
			continue
		}
		if key == iccOption || key == inhibitIPv4Option {
			if value != "true" && value != "false" {
				return nil, 400, fmt.Errorf("bridge option %s requires true or false", key)
			}
			continue
		}
		if key == hostBindingOption {
			if !validBindingIP(value) {
				return nil, 400, fmt.Errorf("invalid bridge host binding IPv4 address %q", value)
			}
			continue
		}
		if key != mtuOption {
			return nil, 400, fmt.Errorf("unsupported bridge option %q", key)
		}
		min := 68
		if request.EnableIPv6 {
			min = 1280
		}
		mtu, err := strconv.ParseUint(value, 10, 32)
		if err != nil || mtu != 0 && (mtu < uint64(min) || mtu > 1500) {
			return nil, 400, fmt.Errorf("bridge MTU must be 0 (default) or between %d and 1500", min)
		}
		request.Options[key] = strconv.FormatUint(mtu, 10)
	}
	if !validName.MatchString(request.Name) {
		return nil, 400, errors.New("invalid network name")
	}
	if !reuse && e.network(request.Name) != nil {
		return nil, 409, errors.New("network already exists")
	}
	n := &projectNetwork{Attachable: request.Attachable, Options: request.Options, Internal: request.Internal, EnableIPv6: request.EnableIPv6, Created: time.Now().UTC(), ID: makeID(), Name: request.Name, Labels: request.Labels, Driver: "bridge", Scope: "local"}
	used := map[int]bool{}
	for _, peer := range e.networks {
		used[peer.Subnet] = true
	}
	for n.Subnet = 1; used[n.Subnet]; n.Subnet++ {
	}
	if reuse && e.network(request.Name) != nil {
		n.Subnet = e.network(request.Name).Subnet
	}
	if n.Subnet > 255 {
		return nil, 409, errors.New("no project subnet available")
	}
	if err := n.configurePool(request.IPAM.Config); err != nil {
		return nil, 400, err
	}
	if existing := e.network(request.Name); existing != nil {
		if existing.Attachable != n.Attachable || existing.mtu() != n.mtu() || existing.isolatePeers() != n.isolatePeers() || existing.omitBridgeIPv4() != n.omitBridgeIPv4() || existing.Options[hostBindingOption] != n.Options[hostBindingOption] || existing.Name != n.Name || existing.Internal != n.Internal || existing.EnableIPv6 != n.EnableIPv6 || !maps.Equal(existing.Labels, n.Labels) || !reflect.DeepEqual(existing.IPAM, n.IPAM) {
			return nil, 409, fmt.Errorf("network %s has conflicting settings", n.Name)
		}
		return existing, 200, nil
	}
	if err := e.writeHosts(n); err != nil {
		return nil, 500, err
	}
	if err := atomicJSON(filepath.Join(e.root, "networks", n.ID, "network.json"), n); err != nil {
		return nil, 500, err
	}
	e.networks[n.ID] = n
	e.networkEvent(n, "create", "")
	return n, 201, nil
}
