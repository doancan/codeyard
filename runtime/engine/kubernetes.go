package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const clusterImage = "rancher/k3s@sha256:ca7f37d993d82ef0dcdcfecb2e0e2618ea541dbaffc620c8cedebe01a82acd0d"
const clusterLabel = "io.codeyard.kubernetes"

const clusterName = "codeyard-k3s"

type clusterInfo struct {
	ID         string
	Config     spec
	HostConfig hostConfig
	State      struct {
		Running  bool
		Status   string
		ExitCode int
	}
}

func clusterCLI(root string, args []string) (int, error) {
	if len(args) == 0 {
		return 125, fmt.Errorf("k8s start|stop|status|delete|kubectl|kubeconfig")
	}
	op := args[0]
	if op != "kubectl" && len(args) != 1 {
		return 125, fmt.Errorf("unexpected arguments for k8s %s", op)
	}
	if err := ensureEngine(root); err != nil {
		return 125, err
	}
	client := socketJSON(filepath.Join(root, "docker.sock"), 5*time.Minute)
	dir := filepath.Join(root, "kubernetes")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return 125, err
	}
	configFile := filepath.Join(dir, "kubeconfig")
	var c clusterInfo
	if op == "start" || op == "delete" || op == "stop" {
		lock, err := os.OpenFile(filepath.Join(dir, "cluster.lock"), os.O_CREATE|os.O_RDWR, 0600)
		if err != nil {
			return 125, err
		}
		defer lock.Close()
		if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
			return 125, err
		}
	}
	var rows []struct {
		ID    string
		Names []string
	}
	if err := client("GET", "/containers/json?all=1", nil, &rows); err != nil {
		return 125, err
	}
	for _, row := range rows {
		if slices.Contains(row.Names, "/"+clusterName) {
			if err := client("GET", "/containers/"+row.ID+"/json", nil, &c); err != nil {
				return 125, err
			}
			if c.Config.Labels[clusterLabel] != "1" || c.Config.Image != clusterImage {
				return 125, fmt.Errorf("container name %s is already in use", clusterName)
			}
			break
		}
	}
	switch op {
	case "start":
		if c.ID == "" {
			if _, err := readImage(filepath.Join(root, "images"), clusterImage); os.IsNotExist(err) {
				if err := client("POST", "/images/create?fromImage="+url.QueryEscape(clusterImage), nil, nil); err != nil {
					return 125, err
				}
			} else if err != nil {
				return 125, err
			}
			ln, err := net.Listen("tcp4", "127.0.0.1:0")
			if err != nil {
				return 125, err
			}
			port := strconv.Itoa(ln.Addr().(*net.TCPAddr).Port)
			ln.Close()
			c.HostConfig.PortBindings = map[string][]binding{"6443/tcp": {{HostIP: "127.0.0.1", HostPort: port}}}
			s := spec{Image: clusterImage, Labels: map[string]string{clusterLabel: "1", "io.codeyard.runtime": "dedicated"}, HostConfig: c.HostConfig, Cmd: []string{"server", "--node-name", "codeyard", "--disable", "traefik", "--snapshotter", "native", "--flannel-backend", "host-gw"}}
			var result struct{ ID string }
			if err := client("POST", "/containers/create?name="+clusterName, s, &result); err != nil {
				return 125, err
			}
			c.ID = result.ID
		}
		if !c.State.Running {
			if err := client("POST", "/containers/"+c.ID+"/start", nil, nil); err != nil {
				return 125, err
			}
		}
		bindings := c.HostConfig.PortBindings["6443/tcp"]
		if len(bindings) != 1 {
			return 125, fmt.Errorf("cluster API port binding is unavailable")
		}
		return 0, writeClusterConfig(root, c.ID, bindings[0].HostPort, configFile)
	case "status":
		if c.ID == "" {
			fmt.Println("absent")
		} else {
			fmt.Println(c.State.Status)
		}
		return 0, nil
	case "delete", "stop":
		if c.ID != "" {
			if op == "stop" {
				if !c.State.Running {
					return 0, nil
				}
				return 0, client("POST", "/containers/"+c.ID+"/stop", nil, nil)
			}
			if err := client("DELETE", "/containers/"+c.ID+"?force=1", nil, nil); err != nil {
				return 125, err
			}
		}
		if op == "delete" {
			if err := os.Remove(configFile); err != nil && !os.IsNotExist(err) {
				return 125, err
			}
		}
		return 0, nil
	case "kubeconfig":
		if _, err := os.Stat(configFile); err != nil {
			return 125, fmt.Errorf("start the cluster to generate its kubeconfig")
		}
		fmt.Println(configFile)
		return 0, nil
	case "kubectl":
		if !c.State.Running {
			return 125, fmt.Errorf("start the cluster first")
		}
		return execCLI(root, append([]string{"-i", c.ID, "/bin/kubectl"}, args[1:]...))
	default:
		return 125, fmt.Errorf("unknown k8s command %s", op)
	}
}

func writeClusterConfig(root, id, port, file string) error {
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()
	run := func(cmdCtx context.Context, args ...string) ([]byte, error) {
		return exec.CommandContext(cmdCtx, exe, append([]string{"exec", id, "/bin/kubectl"}, args...)...).Output()
	}
	inspect := socketJSON(filepath.Join(root, "docker.sock"), 2*time.Second)
	last := "waiting for the guest control connection"
	for {
		stage := "node readiness"
		out, probeErr := run(ctx, "--request-timeout=5s", "get", "node", "codeyard", "-o", `jsonpath={range .status.conditions[?(@.type=="Ready")]}{.status}{" "}{.reason}{": "}{.message}{end}`)
		ready, _, _ := strings.Cut(string(out), " ")
		if probeErr == nil && ready == "True" {
			stage = "default service account"
			_, probeErr = run(ctx, "--request-timeout=5s", "get", "serviceaccount", "default", "-n", "default", "-o", "name")
			if probeErr == nil {
				break
			}
		}
		if ctx.Err() == nil {
			if probeErr == nil {
				last = fmt.Sprintf("%s: Ready=%q", stage, out)
			} else {
				detail := probeErr.Error()
				if exit, ok := probeErr.(*exec.ExitError); ok {
					if msg := strings.TrimSpace(string(exit.Stderr)); msg != "" {
						detail = msg
					}
				}
				last = stage + ": " + detail
			}
		}
		var current clusterInfo
		if err := inspect("GET", "/containers/"+id+"/json", nil, &current); err == nil && !current.State.Running {
			return fmt.Errorf("cluster VM %s (exit %d); see container %s logs", current.State.Status, current.State.ExitCode, clusterName)
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("cluster readiness timed out (%s); see container %s logs", last, clusterName)
		case <-time.After(time.Second):
		}
	}
	configCtx, stop := context.WithTimeout(context.Background(), 15*time.Second)
	defer stop()
	data, err := run(configCtx, "config", "view", "--raw", "--flatten", "-o", "json")
	if err != nil {
		return fmt.Errorf("could not read the cluster kubeconfig: %w", err)
	}
	var cfg struct {
		APIVersion string `json:"apiVersion"`
		Kind       string `json:"kind"`
		Clusters   []struct {
			Name    string         `json:"name"`
			Cluster map[string]any `json:"cluster"`
		} `json:"clusters"`
		Users []struct {
			Name string         `json:"name"`
			User map[string]any `json:"user"`
		} `json:"users"`
		Contexts []struct {
			Name    string         `json:"name"`
			Context map[string]any `json:"context"`
		} `json:"contexts"`
		Current string `json:"current-context"`
	}
	if err := json.Unmarshal(data, &cfg); err != nil || len(cfg.Clusters) != 1 || len(cfg.Users) != 1 || len(cfg.Contexts) != 1 {
		return fmt.Errorf("unexpected cluster kubeconfig format")
	}
	cfg.Clusters[0].Name = "codeyard"
	cfg.Clusters[0].Cluster["server"] = "https://127.0.0.1:" + port
	cfg.Users[0].Name = "codeyard"
	cfg.Contexts[0].Name = "codeyard"
	cfg.Contexts[0].Context["cluster"] = "codeyard"
	cfg.Contexts[0].Context["user"] = "codeyard"
	cfg.Current = "codeyard"
	if err := atomicJSON(file, cfg); err != nil {
		return err
	}
	fmt.Println(file)
	return nil
}
