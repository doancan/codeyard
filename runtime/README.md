# Codeyard Runtime

On Apple Silicon with macOS 13 or later, use the runtime bundled with the editor. On Linux, build the editor from source and install the matching runtime package, which provides the helpers under `/usr/lib/codeyard-runtime`.

Open **View: Containers** from the command palette and select **Enable container environments** on first use. Open **Container actions…** and choose **Run with Codeyard
Runtime…** to run an image such as `alpine echo hello`. Choose **Start Compose
Project** in a folder containing a Compose file to start its services.
**Show Compose Services**, **Show Compose Logs**, and **Stop Compose Project**
operate on that project. In the Compose inventory, each project row has its own Start and Stop controls. Command output appears in Output.

Open a project from its Compose group or inspect the open workspace before starting it. The Structure and Services tabs show dependencies and runtime state. Read the saved configuration to include services that have not been created. Open the Compose file in the editor, save, and apply it in the File tab. Apply targets the selected project name and its files. The Logs tab reads the recent output of each project container.

Select container rows to start, stop, or delete a batch. Deletion only targets stopped containers. The Volumes and Networks pages preview unused resources before cleanup. The engine checks references again when deleting a resource. The **Builds** page lists the last 100 completed Engine BuildKit and `build-native` operations. Search by tag, platform, Dockerfile, status or image ID. A successful build links to the resulting local image. Failed builds show the error. Records survive Engine restarts. Builds executed by an independent buildx builder have their own history.

On the Images page, choose **Pull image…** and enter a registry reference such as `alpine:latest`. The panel shows compressed bytes downloaded and bytes extracted. Cancel a transfer from the Images page, or use **Pull again** in the image detail view to refresh its tag and platform.

On the Images page, **Clean up untagged images** previews the IDs of untagged images with no container references. Confirmation removes only those IDs that are still eligible. The Images page also shows how much BuildKit cache can be cleared. Cleanup rejects active builds and attached builder disks. The Docker build-prune endpoint treats the BuildKit disk as one reusable cache. Default cleanup retains it. An unfiltered all-cache request can reclaim it when idle.

The local runtime keeps running when you quit Codeyard. Enable `window.stopRuntimeOnQuit` in your user settings to stop the engine and its running containers on exit. [Editor lifecycle test](../scripts/test-runtime-editor-quit.py)

Run `codeyard-runtime start-at-login enable` to start the engine in its current store at the next desktop sign-in. macOS uses a user LaunchAgent and Linux uses XDG desktop autostart. Run `start-at-login` to read the preference or `start-at-login disable` to remove the entry. Both changes preserve the current engine session. [Login entry test](../scripts/test-runtime-start-at-login.py)

## Command line

The runner is `Codeyard.app/Contents/MacOS/codeyard-runtime`. These examples
use its short name. The application bundles the engine, Alpine 3.22.8 arm64
filesystem and Compose client. Public registry pulls require internet access.

`codeyard-runtime run` uses the local image when it matches the requested platform (from `--platform` or `DOCKER_DEFAULT_PLATFORM`) and pulls on a cache miss (`--pull=missing`). Use `--pull=always` to refresh a registry tag before starting, or `--pull=never` for offline runs that must use a local image.

Use `codeyard-runtime build-native -t team/tool:dev .` to build from a local base using the bundled runtime. Metadata and local file copies write directly to the image store. A selected stage with a `RUN` instruction starts a temporary runtime to execute that command in a Linux guest. With `-f`, the Dockerfile path is relative to the context directory. Without `-t`, the command prints an untagged image ID you can run.

Use `--build-arg KEY=value` to override a Dockerfile `ARG` or `--build-arg KEY` to pass its value from the calling environment. Declare an argument before `FROM` to select the local base, and redeclare it inside the stage to use its global value there. Only `ENV` persists environment variables in the resulting image. Use `FROM image AS base` and `FROM base AS release` to share a local base and its configuration between stages. The last stage builds by default. Select another with `--target release`. The builder follows the selected stage’s `FROM` and `COPY --from` dependencies. Use `COPY --from=compiler /out/tool /bin/tool` to transfer an artifact from a named stage. A numeric stage index or a local image reference also works. Use `FROM scratch` for a stage with an empty filesystem.

Use `--platform linux/amd64` or `linux/arm64` to require a matching local base. The option takes precedence over `DOCKER_DEFAULT_PLATFORM`. An explicit Dockerfile `FROM --platform=…` also checks the inherited base architecture. Automatic build and target platform arguments are available in `FROM`. Redeclare them with `ARG TARGETARCH`, for example, to use them in a stage.

The native builder supports the metadata instructions `ENV`, `LABEL`, `USER`, `EXPOSE`, `STOPSIGNAL`, `HEALTHCHECK`, `CMD`, and `ENTRYPOINT`. Local-context `COPY` adds regular files and directories as OCI layers. It honors Dockerfile-specific or root `.dockerignore` rules and octal `--chmod`. Both shell and JSON forms of `RUN` write their filesystem changes to a new OCI layer. Use `RUN --network=none` for an offline step. A failed command leaves the output tag intact. For `RUN --mount`, host networking, wildcard copies, symlink sources in the local context, or base images with ONBUILD triggers, use `codeyard-runtime build`.

For Docker Hub official images such as `redis`, the Engine tries the origins in the runtime store’s `daemon.json` in order, then Docker Hub. For example:

```json
{"registry-mirrors":["https://cache.example.org"]}
```

For a private registry with a self-signed certificate, add its exact authority to `insecure-registries`, for example `{"insecure-registries":["registry.lan:5000"]}`. This disables certificate verification for that registry during Docker login, push, pull and managed BuildKit builds. The engine checks for HTTPS before using a plaintext registry. Token services and blob endpoints on other authorities still require verified HTTPS. You can also list an IPv4 or IPv6 CIDR, such as `172.16.0.0/12`. It matches literal registry IP addresses. List DNS names separately. A range must fit within a private network or have a prefix length of at least 16 for IPv4 or 48 for IPv6. For a managed Dockerfile build using a range, pull from the registry IP and port once. BuildKit uses that endpoint while the current settings permit it.

Changes apply on the next pull. Mirrors receive anonymous requests for the original `library/…` repository and must serve the requested platform. Both tag and digest pulls keep the original image reference. A registry pull prints its manifest digest (the index digest for a multi-platform tag). Use `docker pull REPOSITORY@sha256:…` with that value to retrieve the same release after a tag moves. The Engine’s image inspection JSON includes `CodeyardPullMirror` when a mirror supplied the image. For a plain HTTP mirror, also list its exact host and port in `insecure-registries`. The Engine applies these settings to explicit pulls and implicit pulls for a run. The managed BuildKit worker also reads them for each Dockerfile build. BuildKit applies its mirrors to the whole `docker.io` registry and requires one scheme per mirror host and port. Use an address reachable from the builder VM. A loopback address inside the VM refers to the VM itself. External buildx workers use their own BuildKit configuration.

```sh
codeyard-runtime run alpine echo hello
codeyard-runtime run -v "$PWD:/site:ro" -p 8080:80 busybox:1.37 httpd -f -p 80 -h /site
codeyard-runtime run -v demo:/data alpine sh -c 'echo hello > /data/message'
codeyard-runtime run -v demo:/data alpine cat /data/message

codeyard-runtime compose up -d
codeyard-runtime compose ps
codeyard-runtime compose logs
codeyard-runtime compose down
codeyard-runtime shutdown
```

Compose starts the local daemon on demand. To use an existing Docker client,
register the socket with `codeyard-runtime context`. This starts the engine and
preserves the currently selected Docker context. It links the bundled Compose and Buildx clients into the Docker configuration’s `cli-plugins` directory when the corresponding plugin is absent from the configured and system plugin directories. Run `codeyard-runtime context --unlink-plugins` to remove this installation’s links. The socket is private to the current user.

```sh
codeyard-runtime context
docker --context codeyard run --rm alpine echo hello
```

## Multiple windows and the shared guest

On Apple Silicon the shared VM starts at 1 GiB. When the guest reports more than 640 MiB available for ten consecutive one-second samples, its virtio balloon returns 256 MiB to the host. If available memory falls below 320 MiB, the VM requests the full allocation again. This requires a guest balloon driver that can also release memory under OOM pressure. Container cgroup limits continue to apply independently.

The native launcher accepts process overrides before the image name. For example, `codeyard-runtime run --entrypoint /bin/sh -w /tmp -u 1000:1000 alpine -c 'id; pwd'` starts the shell with the selected identity and directory. Use `--entrypoint=` with a replacement command to clear an image entrypoint. `--hostname` sets the container hostname. Pass `--env KEY=value` for a literal or `--env KEY` to use the calling process’s value. An unset host key removes that variable from the inherited image environment. `codeyard-runtime exec` accepts the same user, working directory and environment options for one process.

Pipe data into a VM container with `docker run --rm -i alpine cat` or `docker compose run --rm -T SERVICE`. Use `docker start -ai NAME` to send fresh input on restart. A container started with `docker run -di` keeps stdin open for later attachments.

Start a background command with `codeyard-runtime exec -d NAME COMMAND`. The launcher returns after the Engine accepts the request. To check a background job, get its active ID from `docker inspect --format '{{json .ExecIDs}}' NAME`, then read `GET /exec/ID/json` on the Engine socket. The completed session retains its exit code for inspection. Use `docker events --filter event=exec_die` to see completions. The `exec_create`, `exec_start` and `exec_die` events share an `execID` attribute, and `exec_die` includes the exit code. A detached process using `-di` receives end-of-input on its pipe. With `-dit` it gets a terminal.

Run `codeyard-runtime ps`, `codeyard-runtime logs -f NAME`, or `codeyard-runtime stop NAME` directly. These commands use the Codeyard store selected by `CODEYARD_RUNTIME_STORE` even when Docker is configured for another context. Docker formatting flags, streaming output and exit codes work through the launcher. Container lifecycle, image management, network and volume commands are available this way. `codeyard-runtime start` starts the Engine. Supply a container name to start that container.

Run `codeyard-runtime doctor` to check the guest files, bundled Compose executable, host prerequisites and Engine API at the selected store. Each failed check includes a recovery step. `codeyard-runtime doctor --json` prints one JSON object with `ready` and `checks`. Exit code 0 means all checks passed. Exit code 1 means a check failed or the Engine is stopped. Diagnostics leave the Engine in its current state. Start it with `codeyard-runtime start`.

Use `codeyard-runtime diag logs -n 50` to read the last 50 Engine log lines. Add `-f` to follow the log across restarts. `codeyard-runtime diag report` writes a private JSON file in the current directory and prints its path. Use `--out PATH` to choose a new file. The report includes the host OS and architecture, doctor checks, and up to 100 recent Engine log lines from the last 64 KiB. Lines matching common credential patterns are redacted. Review the report before sharing it.

Editor windows for the same store use one per-user background engine and one macOS menu bar item. Closing the editor leaves containers running. The menu shows the current inventory, opens container details in Codeyard, and can stop containers or shut down the engine.

On Apple Silicon, new containers and Compose projects use a shared Linux VM by default. A project with existing dedicated containers keeps using the dedicated backend. To select a dedicated VM explicitly, use `codeyard-runtime run --dedicated` or the Docker label `io.codeyard.runtime=dedicated`.

The shared guest uses runc and a private writable OverlayFS root for each container. Short-lived, auto-removed jobs have a 64 MiB temporary writable layer. Retained containers have a persistent ext4 upper layer. The shared guest caches unpacked images on a temporary 16 GiB sparse ext4 disk in the runtime store. The disk consumes host space as data is written and is released when the guest shuts down after one idle minute or the Engine exits. Use `codeyard-runtime run --cpus 0.25`, `docker run --cpus 0.25`, or the Compose service setting `cpus: 0.25` to limit a shared or dedicated application container to a quarter of one CPU. Change a running or stopped container with `docker update --cpus 0.5 CONTAINER`. The setting persists across Engine restarts. Application VMs have one virtual CPU and accept nonzero limits from 0.01 through 1.

Use `--cap-drop CHOWN` on `docker run` or `codeyard-runtime run` to remove the ability to change file ownership. Repeat the option to drop more capabilities, or use `--cap-drop ALL` to clear the workload's capability sets. In Compose, use `cap_drop: [ALL]`. Shared and dedicated application containers apply the restriction to the main process and subsequent exec sessions.

Set `--security-opt no-new-privileges` on `docker run` or `codeyard-runtime run` to prevent the workload and its exec sessions from gaining privileges when executing a new program. In Compose, use `security_opt: ["no-new-privileges:true"]`. Shared containers already enable this Linux flag by default. Dedicated containers apply it when requested. The setting survives Engine restarts.

For a memory-backed application directory, use `--tmpfs /scratch:size=2m,mode=0750` with Docker or Codeyard, Docker’s `--mount type=tmpfs,dst=/scratch,tmpfs-size=2m`, or the Compose service setting `tmpfs`. The mount starts empty on every container start and can be writable on a read-only root. Supported options include size, mode, uid, gid, read/write, and the exec, suid and dev flags with their negations. A tmpfs destination cannot hide a configured bind mount or volume.

Use `docker run --read-only`, `codeyard-runtime run --read-only`, or Compose `read_only: true` for a read-only application root. The main process, exec sessions and live file copies see the same mount permissions. Writable volumes and `/dev/shm` remain writable. To copy files into a volume on a read-only container, start the container first.

Set relative CPU priority with `docker run --cpu-shares 2048`, Compose `cpu_shares: 2048`, or `codeyard-runtime run -c 2048`. Values from 2 to 262144 map to Linux cgroup v2 scheduler weights. The default weight corresponds to 1024 shares. In a shared guest, containers competing for its vCPU receive time according to their weights. In a dedicated guest the weight applies within that VM. Use `docker update --cpu-shares 512 CONTAINER` to change a running workload’s priority or set it for the next start.

Shared containers default to a 128 MiB memory limit and a 128-process limit. Use `docker run --pids-limit 32` or Compose `pids_limit: 32` to set a process limit for a shared or dedicated application container. The kernel counts threads and child processes against the same limit. Use `docker update --pids-limit 32 CONTAINER` to change the limit while a workload runs or while it is stopped. Use `--pids-limit=-1` to remove the container-specific cap. Both backends mount a private 64 MiB tmpfs at `/dev/shm` by default. Set its capacity with `docker run --shm-size 96m` or the Compose service setting `shm_size`. Restarting the container creates an empty mount with the same capacity. Set memory in the Run image form (MiB), with `run -m 256m`, through Docker HostConfig.Memory, or with Compose `mem_limit`. A nonzero memory limit must be at least 6 MiB. Dedicated application containers on Linux and Apple Silicon also enforce this limit and accept live changes via `docker update --memory`. The limit applies to the workload and its exec sessions and persists across restarts. BuildKit workers and Kubernetes system VMs do not accept a workload memory limit. The detail view retains up to 60 recent CPU and memory readings in the open window and identifies memory-related exits when Linux reports an OOM kill.

Each project bridge has its own Linux network namespace. Service names and aliases resolve within the project, outgoing IPv4 traffic uses NAT and published TCP and UDP ports default to macOS loopback. Bind mounts expose individual host directories through VirtioFS. Named volumes share an ext4 disk between containers in the guest. A dedicated VM can attach the same disk after the shared guest releases its last mount.

```sh
codeyard-runtime run -d --name web -p 8080:80 busybox:1.37 httpd -f -p 80
codeyard-runtime run --network none alpine echo offline
codeyard-runtime run --dedicated alpine echo dedicated
```

The detached command prints the container ID, which appears in every editor window using this store. The existing `run --shared` shorthand selects the shared guest with offline networking unless a network is supplied explicitly.

Use `docker top CONTAINER -eo pid,ppid,uid,gid,state,comm,args` to inspect processes in a container. Choose columns in display order or set a heading with `-o args=INVOCATION`. PID and PPID identify processes inside the runtime VM. UID and GID are numeric effective IDs. Without column options the command lists PID and command name.

The container detail view refreshes logs automatically. Running containers report CPU, memory and process counts through the stats API. Use `docker system df` for a storage summary and `docker system df -v` for individual images, containers, local volumes and the BuildKit disk. Sizes reflect allocated host blocks for managed disks. Image aliases share one size, and a stopped container still counts as a reference to its image and volumes. The bundled Alpine image adds no separate image-store disk. The inventory shows allocated disk space and which containers use each image, volume and project network.

## Execution and storage

In dedicated mode, the Swift runner starts one Linux VM per running container using Apple's
Virtualization framework. The Codeyard guest agent starts the image's command
with its configured entrypoint, environment, working directory and user. The
Go engine downloads Linux arm64 images by default and stores verified, flattened image
layers as a read-only disk. Linux performs all extraction. The offline Alpine
image is available as `alpine` and `alpine:3.22.8`. Use `codeyard-runtime run --platform linux/amd64 alpine:3.22 uname -m` to run an x86-64 workload. On Apple Silicon this requires Rosetta. On Linux arm64, shared and dedicated guests use the bundled QEMU user-mode emulator. The guest registers the interpreter at boot.

Foreground `run` registers a managed container and automatically removes it at exit.
Its logs, running state and stop action are available to other windows and API clients.
Use `run -d --name NAME IMAGE COMMAND` to detach. API-managed containers retain
their own ext4 disk until removed. On APFS, the first new managed root in a
runtime store prepares an empty 2 GiB ext4 template in a short-lived Linux VM.
The runner publishes it after formatting succeeds. Each new root gets a private
copy-on-write clone. Filesystems without clone support use the sparse disk and
guest formatting path. Existing roots reopen directly. Ordinary named volumes use separate 2 GiB sparse ext4 disks. Bind mounts share an
explicit absolute host directory over VirtioFS. The runtime store defaults to
`~/Library/Application Support/Codeyard/runtime`. Set `CODEYARD_RUNTIME_STORE`
to an absolute directory to use a separate store.

On Apple Silicon, concurrent NAT adapters use distinct MAC addresses. When a VM exits, a later VM can reuse its MAC and DHCP lease across runtime stores. Kubernetes keeps its cluster-specific MAC.

A dedicated VM has one CPU, 1 GiB of memory and an outbound NAT interface. Published TCP
ports default to IPv4 loopback. Each Compose project network has a separate
Ethernet switch, with service names and aliases supplied via a read-only hosts
file.

The Docker API subset covers image pulls and inspection, container
creation, start, restart, logs, wait, stop and removal, registry authentication, image tagging and push, project networks, and named
volumes. Compose projects using prebuilt Linux arm64 images can use these
operations. The Compose client can build Linux arm64 images from Dockerfiles. The Engine build endpoint runs upstream BuildKit inside a managed VM with persistent cache. It accepts a single `linux/arm64` or `linux/amd64` target. Dockerfile `RUN` steps targeting x86-64 use Rosetta on Apple Silicon and QEMU user-mode emulation on Linux arm64. `codeyard-runtime build -t app:dev .` sends the build context to the selected Codeyard store and uses its managed BuildKit worker. Use `--network none` to isolate Dockerfile RUN instructions, or `--network host` to share the builder VM network. The build endpoint also honors `--label` and `--pull`. The bundled `codeyard-runtime buildx` client can create a docker-container builder and load the resulting images directly into Codeyard. For example, run `codeyard-runtime buildx create --name local-build --driver docker-container`, then `codeyard-runtime buildx build --builder local-build --load -t app:dev .`. Use `codeyard-runtime buildx rm local-build` to remove it. Run `codeyard-runtime exec -it NAME /bin/sh` for an interactive shell, or choose **Terminal** or **Open files** in the container detail view.

Use `docker network create --internal private` or set `internal: true` on a Compose network for a project whose services should communicate locally. Shared and dedicated containers attached only to internal networks have no default route. Connecting an ordinary network enables outbound access. Disconnecting the last ordinary network removes that access while traffic between internal peers continues. These settings persist across engine restarts.

Use `docker run --network container:NAME IMAGE` or Compose `network_mode: service:NAME` to reach a sibling container on loopback. On the network owner, set the label `io.codeyard.runtime=shared` (Apple Silicon or Linux) or `io.codeyard.runtime=native` (Linux). The joining container inherits the owner’s backend by default and needs the owner running at startup. Configure port publishing, host entries and DNS on the owner. A sidecar can stop or restart independently. For a dedicated application VM, label the owner `io.codeyard.runtime=dedicated` on creation. On Apple Silicon and on Linux ARM64 with an ARM64 image, a newly created application owner with up to 16 compatible mounts can accept its first sidecar while already running on the default bridge, a named bridge, the host network or an offline network. For other dedicated owners, declare the first sidecar before starting or copying files into the owner. Compose creates both containers before starting them. With the CLI, use `docker create` for the owner and first sidecar, then start the owner followed by the sidecar. Later sidecars can join this group while the owner runs. The group has its own guest kernel and keeps the sidecar running when the owner exits. After the last member and any offline file operations finish, the VM stops. Starting the group again boots a new kernel with the current VM settings. Restart a sidecar to join a restarted owner's new network namespace. Group members can share named bind and local ext4 volumes, including read-only mounts. On macOS each distinct ext4 volume in a dedicated group uses one of the guest’s 16 host directory slots while mounted. A local ext4 volume becomes available to another VM after its last running user releases it.

On native Linux, `docker run --label io.codeyard.runtime=native --network host IMAGE` shares the engine host’s network namespace, including loopback, and uses its DNS configuration by default. Port publishing is ignored in this mode. Use Compose `network_mode: host` with the same native label. For an HTTP service listening on loopback, run `codeyard-runtime https NAME PORT/tcp`, or omit the port when the service exposes a single TCP port.

On Apple Silicon and Linux, `docker run --network host IMAGE` or Compose `network_mode: host` selects a dedicated application VM by default. The engine polls the workload’s listening TCP sockets and bound UDP sockets. The host listener mirrors the guest bind address. Services bound to `127.0.0.1` or `::1` stay on host loopback. Services bound to `0.0.0.0` or `::` listen on all host interfaces of the same address family, subject to the host firewall. A port already in use on the host is retried while the guest continues listening. The forward closes after the workload releases the port or the VM stops. TCP and UDP can share the same port number. Datagrams from a host client retain their guest-side source port across packets. On Apple Silicon and Linux, host-mode VMs can reach IPv4 TCP services listening on the engine host’s `127.0.0.1` or `0.0.0.0` through the same port on guest `127.0.0.1`. A guest-local service on that port takes precedence. The engine excludes its own forwarding sockets. On both platforms, a guest can also reach an IPv6 TCP service through the same port on `::1`, with the same local precedence. Apple Silicon uses the private VM control channel for both families. Linux uses the QEMU gateway for IPv4 and the private channel for IPv6. Host-mode VMs can reach UDP services on the same IPv4 and IPv6 loopback ports through the private channel. Each guest UDP sender keeps its own host socket. After the next port inventory, a guest-local UDP service takes priority and releasing it restores the host service. Add the label `io.codeyard.runtime=shared` to use host mode in the shared VM. These workloads share a network namespace and can reach one another over loopback. An ordinary shared container keeps its own network namespace. Stopping a host-mode container retains the namespace and outbound route for remaining participants.

Use `docker network create --ipv6 project` to add an IPv6 /64 to a project bridge alongside IPv4. Supply `--subnet fd42:42::/64` to choose the IPv6 prefix. Shared containers and dedicated VMs on the same named project bridge can reach each other by service alias, IPv4 or IPv6. Each project uses a separate Ethernet segment, including projects with overlapping subnets. Docker assigns an address on attachment and also accepts an explicit `--ip6` on container creation or network connect. In Compose, set `enable_ipv6: true` on the network. A service can specify `ipv6_address` from a configured subnet. The IPv6 prefix is on-link. Outbound NAT uses IPv4.

Set the Linux host and domain names with `--hostname worker --domainname demo.internal`. On a project bridge, the workload can reach its own address as `worker.demo.internal`. With `--network none`, the kernel still reports the configured names.

Add a container-local hosts entry with `--add-host api.local=192.0.2.17`. The Docker API, Compose `extra_hosts`, and the Codeyard run command accept IPv4 and IPv6 addresses. Use `--add-host gateway.local:host-gateway` on a networked container to resolve the guest’s host gateway. Literal addresses work with `--network none`.

Use `--dns` to select a resolver, `--dns-search` to set search domains and `--dns-option` to pass resolver options. Shared and dedicated containers apply these to their own `/etc/resolv.conf` on each start. For example, `--dns 192.0.2.53 --dns-search test.internal --dns-option timeout:1` lets a workload look up short names through a DNS server on its project network.

Shared containers can join multiple Compose bridges at creation. On Apple Silicon and Linux arm64, `docker network connect` and `docker network disconnect` also change shared project interfaces while a workload runs. Removing its primary interface moves the default route to the next attached network. Removing its last interface leaves loopback active. On each attached project network, services resolve by alias and by `<service>.<project>.codeyard`. Each guest publishes complete project name updates to its local hosts file. Existing records stay readable while a rename or removal propagates. For published ports, the detail view opens `http://<service>.<project>.localhost:<port>` in browsers with localhost subdomain support. The numeric loopback binding is also displayed.

On Apple Silicon and Linux arm64, dedicated containers created on named project bridges can join multiple bridges at startup or change them while running with `docker network connect` and `docker network disconnect`. Disconnecting the last project bridge removes both the project interface and the NAT uplink from the workload until it reconnects. A dedicated container started with default NAT can attach its first named project bridge while running. Removing that bridge preserves its original NAT uplink. The read-only hosts file includes image records and current project aliases. Export preserves the underlying image file and any original symlink.

Use `docker inspect -f '{{.Path}} {{json .Args}}' CONTAINER` to see the executable and arguments selected at creation. A new `--entrypoint` clears the image’s default command. To run a command directly, pass `--entrypoint=` and specify the command after the image name. Containers inherit the working directory from the image. Use `docker run -w /project` to set it at creation or `docker exec -w /tmp CONTAINER pwd` to select an existing directory for one command.

Docker health checks run inside shared, dedicated and native Linux application containers. Use `docker inspect` for the status, failure streak and last five results, or `docker ps --filter health=unhealthy` to find failing services. Restarting a container resets its failure streak and health status while retaining its recent probe results. During the start period, checks use the start interval until the first success, then switch to the regular interval. Compose can wait for a dependency with `condition: service_healthy`. Timed-out checks and their child processes are terminated together.

Use `docker events --filter event=health_status` to follow health transitions. Container create, start, pause, unpause, rename, update, restart, stop, kill, die and destroy actions are also streamed. Use `--since` and `--until` to query the last 256 events held in memory by the current Engine process. Rename events include the new name in `name` and the previous slash-prefixed name in `oldName`. On user-defined networks, peers can resolve a running container by its new name and its configured aliases. Stopping it withdraws those records until its next start. Exit events include the workload exit code and kill events include the requested signal. Filter by `type=network` for bridge creation, removal and workload connections, or by `type=volume` for named-volume creation, mounts, unmounts and removal. Image events cover tags, pulls, pushes, archive saves and loads, and removal. An `untag` event records removal of a reference. A `delete` event records removal of the image content.

Use `docker logs --tail` to select the last lines across the requested streams, including after a restart. Add `--timestamps`, `--since` or `--until` to inspect a time window. With `--follow --tail 0`, output starts at the next new line. Logs recorded before timestamp support remain readable and count toward line tails. Time filters select only lines with a recorded capture time.

The Engine wait endpoint accepts `not-running`, `next-exit` and `removed`. The default `not-running` wait follows automatic retries and returns the terminal exit code for that sequence. A later manual start cannot replace that result. Use `next-exit` before starting a short-lived container to capture the exit code of its next individual run. Use `removed` to wait through stops and restarts until the container is deleted.

Send a signal to the main application process with `docker kill --signal HUP`. Shared and dedicated application containers accept standard Linux signal names and numeric values from 1 to 64. For example, an application can reload its configuration on HUP and keep running. Sending HUP or USR1 preserves its restart policy if the process later exits.

Containers inherit the image’s `STOPSIGNAL`. Set a different default with `docker run --stop-signal SIGUSR1`, or override it once with `docker stop --signal` or `docker restart --signal`. Without a configured signal the engine sends SIGTERM.

Set a container’s shutdown grace period with `docker create --stop-timeout` or `docker run --stop-timeout`. The default is 10 seconds. Both `docker stop -t` and `docker restart -t` override it for one operation. A positive value gives the workload time to handle its stop signal before the engine forces termination. Zero forces immediate termination and -1 waits indefinitely.

Docker workloads can use `--restart=always` or `--restart=unless-stopped` to restart after any exit and recover when the engine starts. Both honor an explicit stop while the engine runs. On the next engine start, `always` resumes a previously started container, and `unless-stopped` preserves a manual stop. Containers that have only been created stay stopped. For records written before manual stops were tracked, `unless-stopped` leaves previously exited workloads stopped.

Docker workloads support `--restart=on-failure` and `--restart=on-failure:N`. After a nonzero exit the engine retries the same container with increasing delays. A successful exit or an explicit stop ends the retry sequence. Use `docker update --restart` to change the policy and `docker inspect` to read `RestartCount`.

Use `docker volume ls -f driver=local -f label=project=demo -f dangling=false` to find a project’s volumes referenced by containers, including stopped containers. Add `-f name=^data$` for an exact name.

Use a named local bind volume to share an existing host directory through Docker or Compose:

```sh
docker volume create --driver local --opt type=none --opt o=bind --opt "device=$PWD" project-files
docker run --rm -v project-files:/project alpine ls /project
```

Compose accepts the same `type`, `o` and absolute `device` under the volume’s `driver_opts`. At container creation, a writable empty directory receives the initial files from the image’s mount destination. Existing contents take precedence. Use `volume-nocopy` to keep an empty directory, or set the driver option `o=bind,ro` to leave the backing directory read-only throughout preparation and execution. Removing the volume retains the host files. Use `--mount type=volume,source=project-files,target=/app,volume-subpath=src` to expose an existing directory or regular file within the volume.

For an NFS export, create a named volume with `docker volume create --driver local --opt type=nfs --opt device=:/export --opt o=addr=nas.local,nfsvers=4.1,rw data`, then attach it with `-v data:/data`. Compose accepts the same options in `driver_opts`. The Engine resolves the server name on the host. The Linux guest needs a route to that address. Both VM modes mount over TCP and support export subpaths, read-only mounts, and NFS options including `hard`, `soft`, `timeo`, `retrans` and `noatime`. The export supplies its own initial contents. NFSv3 also uses the mount service. Use `mountproto=tcp,nolock` for an export without remote locking.

Create an anonymous volume with `docker run -v /data` or `docker volume create` without a name. Dockerfile `VOLUME` paths get anonymous volumes unless an explicit mount covers the destination. At container creation, the Engine initializes an empty volume from the image directory, including for a read-only workload mount. Both backends use the shared guest’s disk-backed image cache for preparation. If a dedicated VM holds the disk, preparation waits until the new container starts. Use `--mount type=volume,source=data,target=/data,volume-nocopy` to skip this copy. Container restarts reuse the same volume. Removing a container with `docker rm -v` or `--rm` cleans up its anonymous volumes once unused. `docker volume prune` removes unused anonymous volumes and `--all` also includes unused named volumes. The prune endpoint supports label filters and reports reclaimed allocated disk space.

`docker container prune` removes created and exited containers matching the requested label and creation-time filters. Stopped Codeyard machines and the local Kubernetes cluster survive both `docker container prune` and `docker system prune`. Remove them explicitly with `machine delete NAME` or `k8s delete`. Named volumes and project networks remain available after container removal. The reclaimed-space estimate counts the allocated blocks of each removed container’s writable disk.

A project bridge supports a custom IPv4 subnet, gateway and static endpoint addresses. For example, `--subnet 192.0.2.0/24 --ip-range 192.0.2.64/28 --aux-address printer=192.0.2.68` limits automatic allocation to the /28 and reserves the printer address. Explicit container addresses can use any available address in the parent subnet. IPv6 pools accept the same range and reservation options. `docker network inspect` lists active project members by container ID with their current name, endpoint ID, interface MAC and IPv4 address with prefix length. Stopping a container removes it from the active list and restarting it restores its entry. `docker network prune` removes unused project bridges and accepts `label`, `label!=` and `until` filters. Created and stopped containers retain their network reservations. Shared bridge containers and networked dedicated containers resolve `host.docker.internal` to the host gateway. On Apple Silicon, dedicated and shared applications on a bridge with external connectivity can also reach IPv4 TCP and UDP services listening on Mac loopback through this name. On an external IPv6-enabled project bridge, the name also resolves to the reserved subnet base. TCP and UDP to that address reach listeners on Mac `::1`. When that bridge disconnects, IPv6 connections close and the name follows the next external IPv6 attachment. Set `CODEYARD_BRIDGE_HOST_LOOPBACK=off` in the engine environment before startup to disable that relay. Removing the last external attachment closes existing relayed connections. Services bound directly to the virtual network interface remain reachable from externally connected workloads when the relay is disabled. On Linux, QEMU forwards the gateway address to host loopback, so services listening on 127.0.0.1 are reachable at their listening port.

Set the default IPv4 host address for published ports with `docker network create -o com.docker.network.bridge.host_binding_ipv4=0.0.0.0 devnet`. This example listens on all IPv4 interfaces. An explicit address such as `-p 127.0.0.1:8080:80` overrides the network setting. Without either setting the Engine uses loopback.

Use `docker run -p 8080 IMAGE` to assign an available TCP port, or `-p 8080/udp` for UDP. Use `docker run -P IMAGE` to publish the ports exposed by the image or by `--expose`. Run `docker port CONTAINER` to see the active mappings. Automatic assignments last for one run and can change on restart.

Use `docker network create -o com.docker.network.bridge.enable_icc=false private` to block direct traffic between workloads on that bridge. Other bridges keep their own connectivity settings. Explicitly published ports remain accessible from the host. On an internal network, `com.docker.network.bridge.gateway_mode_ipv4=isolated` or `com.docker.network.bridge.inhibit_ipv4=true` leaves the bridge without an IPv4 address. Peers can still communicate when inter-container communication is enabled. Compose accepts these options in the network's `driver_opts`.

Set a project bridge's MTU with `docker network create -o com.docker.network.driver.mtu=1400 devnet` or the same Compose `driver_opts` key. The MTU applies to that network interface in both VM modes, including live attachments. The virtual trunk supports up to 1500 bytes. IPv4 accepts values from 68 and dual-stack networks from 1280. Zero selects the default. The Engine also records the bridge’s `--attachable` flag, including Compose `attachable: true`, and preserves both options when importing a container.

To share one pair of loopback ports across container hostnames, run `codeyard-runtime domains set --http 8080 --https 8443`. A running container named `web` then answers at `http://web.localhost:8080` and `https://web.localhost:8443`. Compose service names and the `io.codeyard.https.name` label work with both protocols. The router selects the same backend port as the `https` command. When a workload offers multiple services, set `io.codeyard.domains.port=8080` to select its container TCP port. A hostname shared by multiple running containers needs a unique label before it can route.

The shared listeners start disabled. Run `codeyard-runtime domains` to see the active ports, CA certificate path and any startup error as JSON. Use the CA with `curl --cacert`. Change either port with `domains set`, use `domains reset` for ports 80 and 443, or `domains off` to release both. Port changes take effect immediately and survive engine restarts. If a new port is occupied, the existing configuration stays active. Per-service HTTPS URLs work independently.

If a client cannot resolve container names under `.localhost`, run `codeyard-runtime domains dns 1053` and configure its resolver to forward that zone to `127.0.0.1:1053`. The optional DNS listener answers A and AAAA queries over UDP and TCP for running containers. It picks up renames and reports ambiguous names. The port setting survives engine restarts. Run `domains dns` to inspect the port and any startup error, or `domains dns off` to release it. Other DNS zones should keep using their usual resolver.

Enabling the DNS listener also enables `.codeyard.local` aliases on the shared HTTP and HTTPS ports. For example, `api.demo.localhost` also answers at `api.demo.codeyard.local`. Forward the `codeyard.local` zone to the runtime DNS port to use these names. For HTTPS, use the certificate at the `AliasCA` path printed by `domains dns` with `curl --cacert`. This separate CA is constrained to `codeyard.local`, so existing stores keep their original `.localhost` CA and trust settings. Disabling runtime DNS turns off the aliases.

On macOS, an administrator can run `codeyard-runtime domains dns register 1053` after enabling the listener on port 1053. The command writes a resolver file for the `codeyard.local` zone in `/etc/resolver`. Use `domains dns unregister` to remove the Codeyard rule. Apple’s native DNS client passed A and AAAA queries using the generated file in an isolated directory. Automatic discovery by the system resolver still needs a privileged host test.

On Ubuntu 24.04 with the systemd-resolved stub at `127.0.0.53`, container names under `.localhost` already resolve to loopback. With the Codeyard DNS listener off, the system resolver returned A and AAAA records and HTTPS reached both a dedicated and a shared VM. Run `scripts/test-runtime-domains.py BUNDLE --linux-resolved` in a Linux test environment with an active stub and mount namespace privileges to repeat this check.

On Linux systems already using the standalone dnsmasq service and its `/etc/dnsmasq.d` directory, an administrator can run `codeyard-runtime domains dns register 1053` after enabling the runtime listener on port 1053. This installs a forwarding rule for `.localhost` and `.codeyard.local` and restarts dnsmasq. Running the command again upgrades an older Codeyard rule. To remove it, run `codeyard-runtime domains dns unregister`. If you change the runtime port, register the new port too. This was tested with the Ubuntu 24.04 dnsmasq service.

On Debian and Fedora Linux, an administrator can run `codeyard-runtime domains trust` to add the runtime CA to the system certificate store. Set `CODEYARD_RUNTIME_STORE` to the same absolute store path used to enable HTTPS when running the command as root. Run `domains untrust` with that store before deleting or replacing it. Applications using their own trust database may require separate configuration.

For an HTTP service on a published or exposed TCP port, choose **Open local HTTPS** in the detail view or run `codeyard-runtime https CONTAINER`. The command prints a local HTTPS URL. Its port listens on `127.0.0.1` and, when IPv6 loopback is available, on `::1`. If several TCP ports are published, supply the host port, for example `codeyard-runtime https web 8080`. With no published ports, the command selects a single exposed TCP port. If a VM workload declares no ports, the command checks its running processes for IPv4 TCP listeners on 127.0.0.1 or 0.0.0.0. It selects a single listener or lists the choices. A sidecar’s sockets are excluded even when it shares the same network namespace. To reach a container port directly, use `codeyard-runtime https web 8080/tcp`. This also works for undeclared ports and leaves `docker port` unchanged. Use `https --json CONTAINER [HOST_PORT | CONTAINER_PORT/tcp]` for both the URL and the local CA certificate path. Clients such as curl can trust that certificate with `--cacert`. While the CA is valid, the proxy renews the service certificate on the first TLS handshake within a day of expiry or after expiry. The HTTPS URL and CA stay the same.

A standalone container named `web` gets the hostname `web.localhost`. Renaming it moves its active HTTPS routes to the new hostname and reuses their ports when available. Set `--label io.codeyard.https.name=api.dev` to use `api.dev.localhost` for HTTPS across renames. This label takes precedence over the Compose service and project. A Compose service keeps its service/project hostname across container renames. Stopping a container closes its HTTPS listeners. Starting it again restores previously opened HTTPS URLs, even after an Engine restart or a change to an automatically assigned HTTP port. If another process has taken the previous HTTPS port, the runtime selects a free one. Open local HTTPS again to see the new URL.

Use `docker network ls --filter type=custom --filter dangling=true` to list project networks with no running endpoints. The short IDs from `docker network ls -q` work with inspect, connect, disconnect, remove, and container creation. Exact network names take precedence, and ambiguous ID prefixes return an error. Listing also supports network name and ID patterns, driver, scope and labels. A stopped container can still reference a listed network. Codeyard protects that network during `docker network prune` so the container can reconnect on restart.

Use `docker ps --filter network=my-network` to find members of a project network by name or network ID prefix. The network filter also accepts `host`, `none`, and `bridge`, including the implicit default bridge of a dedicated VM. Use `docker ps -a --filter volume=my-volume` to include stopped containers that mount a volume. The volume filter also accepts the container mount destination. Combine the two filters to find containers that use both resources. To find a running container by port, use `docker ps --filter publish=8443` for the host port or `docker ps --filter expose=8000-8099/tcp` for a container port. The latter also matches ports declared with `--expose` alone.

Use `docker search --filter is-official=true --limit 10 busybox` to find public Docker Hub images before pulling. Search also accepts a minimum star count (`--filter stars=5`).

Run `codeyard-runtime scan IMAGE` to scan a local image by tag or ID. The command exports its layers to a temporary archive and prints match counts by severity. The runtime uses Grype from your PATH when available. Otherwise it downloads Grype 0.122.1 for macOS or Linux (arm64 or amd64), checks the release archive against its pinned SHA-256 digest, and caches the executable under the runtime store. Grype uses its configured vulnerability database and may download it on first use. Completed JSON reports are kept in the runtime store. Run `codeyard-runtime scan --history IMAGE` to list report paths, newest first. Use the original full image ID to find its reports after a tag moves or an image is removed. In the desktop Images page, open an image and choose **Scan image**. The detail view shows the total match count and up to five findings ordered by severity. Choose **Scan history** to reload previous scans, then **Open scan report** beside a timestamp to read the full JSON in the editor.

Use `docker image ls myorg/app` to list the local tags for a repository. The list supports `reference`, `label`, `dangling`, `before` and `since` filters. For example, `docker image ls --filter since=myorg/app:v1 --filter before=myorg/app:v3` selects images created strictly between those revisions. Either boundary accepts a tag, digest or unambiguous image ID prefix. If a tag moves to a new image, existing containers keep the original image when restarted. The Images page shows an untagged image by its full ID, lists the containers using it and offers removal once its last container is deleted. An unambiguous short ID from `docker image ls -q` can be passed to `docker image inspect`, `docker history`, `docker run` or `docker save`. To remove an untagged image, use `docker image rm ID` once its containers are removed. Use `docker image inspect` to see all current tags on an image. When present in its OCI configuration, inspection also reports the creation timestamp, author, latest history comment and platform variant. For example, `docker commit -a "Build team" -m "Prepared fixtures" CONTAINER app:test` records the author and comment in the image. A commit retains the source platform variant and the effective container environment. For example, `-e LOG_LEVEL=debug` replaces the inherited value, and `-e LOG_LEVEL=` records an empty value. Open **Image history** in the image detail view to see recorded build commands, comments and layer sizes, newest first. The same steps are available through `docker image history --no-trunc IMAGE`. Add `--platform linux/amd64` to request history for that architecture. If the local tag points to a different architecture, the Engine returns an error. Sizes are stored layer blob sizes in bytes. Metadata-only steps use zero bytes, and ancestor image IDs appear as `<missing>` when only the final image is available. `docker image prune` removes unused untagged images. Add `--all` to include unused tagged images. Both modes protect the bundled image and every image referenced by a container, including stopped containers. Use `--filter label=KEY=VALUE` or `--filter until=24h` to narrow cleanup. The reported reclaimed space counts allocated image disk blocks.

Use `docker save -o app.tar myorg/app` to export every local tag in a repository. Use `myorg/app:release` to export a single tag. To back up an untagged image, pass its full `sha256:…` ID to `docker save`. Loading the archive restores that ID and leaves newer tags in place. The same archive can contain both an untagged ID and a tagged revision. Run `docker load -i app.tar` against the destination store to restore the tags and their images. Use `docker save --platform linux/arm64` or `docker load --platform linux/amd64` to select an architecture. Docker CLI versions with multi-platform selection also accept a comma-separated list. When archive entries share a tag, loading one platform assigns that tag to the selected image. Codeyard also reads gzip, bzip2, xz and zstd compressed tar archives, including from standard input (for example, `docker load < app.tar.gz`). To import directly from a configured Docker context, use `codeyard-runtime import-images desktop-linux myorg/app:release`. This command uses the bundled Docker CLI and stages the source archive in the Codeyard store for the duration of the import. Imported tags replace matching local tags. `docker diff` lists added, modified and deleted paths on created, running, paused and exited containers in either backend. It excludes mounted volume data and preserves the lifecycle state. Shared containers inspect their writable layer. Dedicated containers compare their root disk with the original image, so runtime depends on image and disk contents. `docker export` archives the root filesystem of a created, running or exited container in either backend. Exporting a stopped container preserves its state. `docker commit` creates a runnable image from the same lifecycle states, preserving the container command, environment and working directory. Repeat `--change` to apply Dockerfile instructions in order. For example, `docker commit -c 'ENV MODE=test' -c 'CMD ["printenv","MODE"]' CONTAINER app:test` creates an image that prints `test` when run without a command override. Omitting the repository creates an untagged image accessible by its returned ID. Engine API clients can send a configuration object in the body of `POST /commit`. With an override such as `{"Env":["MODE=test"]}`, Dockerfile changes expand variables against the request first, and missing settings are then inherited from the source container. An empty object applies changes against the source configuration directly. Both capture the image directory underneath a mounted volume and exclude the volume data. Use `docker cp` for files and directories in either direction on running shared or dedicated containers, including mounted volumes. Use `docker cp -a` to preserve numeric file and directory ownership when copying into a running container. Before the first start and after exit, `docker cp` reads and writes the persistent root filesystem, named volumes, volume subpaths and host binds. Each mount retains its access mode, including writable mounts on a read-only root. The shared guest opens the container’s filesystem in a private mount namespace. A dedicated container uses a temporary guest that attaches its disks and binds without executing the entrypoint. Its volume disks must be available for exclusive attachment. While stopped, paths covered by tmpfs during execution expose the underlying root filesystem. Starting the container mounts fresh tmpfs instances at those paths. `docker commit CONTAINER IMAGE:TAG` pauses the workload during the copy by default. A previously paused workload stays paused.

Use `codeyard-runtime import-container desktop-linux SOURCE [DESTINATION]` to copy a standalone Linux container into Codeyard. The command snapshots its exported root filesystem as a new local image and creates the destination container stopped. Start it with `docker start DESTINATION` on the Codeyard context. Its command, environment, working directory, file ownership and supported runtime settings travel with it. Stop active writers first if you need a consistent filesystem snapshot. The source daemon's standard host settings map to Codeyard defaults. A custom setting that Codeyard cannot represent causes an error. Local Docker volumes are copied under their source names. Multiple mounts of one volume share one restored copy and keep their individual access modes and subpaths. For example, `--mount type=volume,src=project,dst=/app,volume-subpath=services/web` exposes the existing `services/web` directory at `/app`. A subpath can also select a regular file. The import copies the full volume, including siblings that the mount does not expose. A pre-existing destination volume causes a conflict. Volume copies are staged before the container is created. Stop writers on all source volumes for an application-consistent copy. Local project bridges carry their address pools, internal flag, labels, endpoint aliases and requested IP addresses. An existing destination bridge is reused only when its configuration matches. For each host directory or regular-file bind, pass `--bind CONTAINER_PATH LOCAL_PATH` before the context name. For example, `codeyard-runtime import-container --bind /app "$PWD" desktop-linux web restored` connects the existing local directory to `/app` with its source mount’s read/write mode. The contents come from the selected local path. For a single file, Codeyard opens the selected inode and serves it over a private VM channel. The guest receives only that file. In-place edits are live, and restarting the container picks up an atomically replaced file. Single-file binds support private and shared memory mappings. On a writable bind, applications can flush mapped changes to the host file with `msync(MS_SYNC)`. Copy any required remote files there before starting the container. Custom network drivers, unsupported bridge options and non-private bind propagation require separate migration.

Use `codeyard-runtime import-volume desktop-linux project_data restored_data` to copy a named volume into a new local volume. Omit the destination name to keep the source name. Stop writers first if the application needs a consistent snapshot. The source Docker context runs Alpine 3.22.8 with the volume mounted read-only. Codeyard stages a tar archive on the host and restores it in an offline VM before publishing the new volume. Before extraction, the importer sizes a sparse ext4 disk from the uncompressed file sizes and entry count. It reserves space for filesystem metadata and later writes, with a minimum capacity of 2 GiB. Allow host space for both the tar archive and the restored data. The import carries volume labels, numeric ownership, mode bits and links. Existing destination names are rejected.

Shared containers and dedicated application containers support `docker pause`, `docker unpause`, `docker top` and live updates to the memory limit. A paused application keeps its processes and memory. The Engine resumes those processes when stopping or restarting the container. Image details show the platform, command, allocated disk space and containers using the image. A registry image can be pulled again for the same platform. Removing its last tag reclaims the disk when no container uses it.

## Host USB devices

Open **Containers → USB** to list host devices, search by port, name or vendor/product ID, and refresh the list with the Engine stopped. On Linux, **Attach device…** lists running dedicated application containers. Choose a container to attach the device, then use **Detach device** to release it.

Run `codeyard-runtime usb list` to see the host port, vendor/product IDs and product name of connected USB devices. Use `usb list --json` for the same fields as a JSON array. The port identifier is the macOS USB location ID or the Linux sysfs device name. Enumeration runs on the host and works while the Engine is stopped.

Dedicated application VMs use an xHCI controller on Linux and on Apple Silicon with macOS 15 or newer. In a dedicated group, the owner can read the virtual root hub descriptors through `/dev/bus/usb`. Sidecars have no USB device nodes, including after the owner exits. The [controller test](../scripts/test-runtime-usb-controller.sh) exercises these cases on Linux ARM64 and Apple Silicon. Physical forwarding through Apple's Virtualization framework on macOS 27 still needs a foreground app provisioned for USB access and an integration with the running VM. macOS rejects an ad-hoc executable signed with the restricted entitlement. [Apple’s Claim USB Accessory documentation](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.accessory-access.usb)

On Linux, use `codeyard-runtime usb attach PORT CONTAINER` with a running dedicated application container. In a private group, select the original network owner. Stopping that owner releases its USB assignments while running sidecars keep their kernel. The restarted owner can request the port again once it is free. Choose a peripheral port from `usb list` and pass the container name or ID. The guest exposes its assigned device node under `/dev/bus/usb`. The host account running the Engine needs read/write access to the USB device. Run `codeyard-runtime usb detach PORT CONTAINER` to return it to the host. Stopping the VM releases its devices.

The dedicated Linux guest loads the FTDI, CP210x, CH341, PL2303 and CDC ACM drivers. When a driver creates a `/dev/ttyUSB*` or `/dev/ttyACM*` node, the runtime exposes it inside the container. The device nodes allow read/write access for root and group 20 (dialout) and disappear on detach. In a private group the original network owner receives the TTY in its private `/dev`. A Linux ARM64 [serial loopback test](../scripts/test-runtime-peer-usb-serial.py) exercises repeated FTDI hotplug, 115200-baud I/O as a member of dialout, sidecar isolation and node removal. Applications using raw USB can access `/dev/bus/usb` and may need to release the kernel driver before claiming a serial interface.

Run `scripts/test-runtime-usb-hotplug.sh LAUNCHER PORT --peer-group` with a disposable USB peripheral to verify release on owner stop and reassignment to another VM. Use `--live-peer` on Linux ARM64 to join the first sidecar after the owner starts. To verify an adapter with TX connected to RX, run `scripts/test-runtime-usb-hotplug.sh LAUNCHER PORT --serial-loopback`. The test attaches the selected device to a disposable running container, sends and reads back a message at 115200 baud, detaches it, and checks that the TTY disappears.

## Native Linux containers

On Linux, install `runc` and `umoci` to run a local image directly on the host kernel. The image architecture must match the host. For example, on Linux ARM64:

```sh
codeyard-runtime run --native alpine:3.22.8 uname -m
docker --context codeyard run --rm --network none --label io.codeyard.runtime=native alpine:3.22.8 id
```

The CLI selects an isolated network namespace for `--native`. Each container keeps its writable filesystem across stops and restarts. The native backend supports logs, signals, pause and resume, restart policies, read-only roots, tmpfs, and CPU, memory and PID limits. Resource controls require a delegated cgroup. An unprivileged engine uses a rootless OCI bundle and requires user namespaces.

Open a shell in a running native container with `codeyard-runtime exec -it CONTAINER sh`. Docker exec supports detached commands, user and environment overrides, working directories, and terminal resizing. Use `docker cp` to transfer files in either direction before first start, while running, and after exit. Running containers expose their mounted filesystem, including tmpfs. Created and stopped containers expose their persistent root. Read-only roots reject writes. Use `docker export` to stream the persistent filesystem as a tar archive in any lifecycle state. The archive includes the image directories underneath runtime mounts.

A privileged Linux engine can attach ordinary named and anonymous local volumes with `-v` or `--mount`. Native containers on the same host can mount the same ext4 volume concurrently. They share one Linux loop device, see each other’s writes, and retain individual read-only and subpath settings. A VM can attach the disk after the last native attachment releases it. Native containers can attach it again after the VM releases it. Before first start and after exit, `docker cp` also mounts the attached volumes and honors each attachment’s access mode. A writable volume remains writable inside a read-only root.

With a privileged Linux engine, iproute2 and `/dev/net/tun`, native containers can join a project bridge (`docker network create --internal NAME`). Peers on that network, including VM workloads, can use container names and aliases. TCP and UDP port publishing and local HTTPS are available on these bridges. Use `docker network connect` and `docker network disconnect` to change project bridge membership while the workload runs. Port forwarding follows the remaining primary interface. Disconnecting the last bridge leaves the workload isolated across restarts until another bridge is attached.

On the default bridge and user-defined external bridges, a privileged native engine uses `slirp4netns` for outbound IPv4 and DNS. Install `slirp4netns` alongside iproute2 to use this mode. Docker selects it when a native container has no network option. For the runtime CLI, select it with `codeyard-runtime run --native --network bridge IMAGE COMMAND`. A container starting on an external network receives its uplink before the application starts. Connecting the first external bridge enables outbound access on a running container. Disconnecting the last one removes the uplink and preserves its internal connections. Docker DNS server, search and option settings are supported. Use Docker `--add-host` or Compose `extra_hosts` for container-local IPv4 and IPv6 names. On native bridges, `host-gateway` resolves to the Linux engine’s outbound IPv4 address. Host services listening on that address are reachable from containers with egress.

A privileged Linux engine also supports host file and directory bind mounts and Docker local-driver NFS volumes. For NFS, the host kernel must support the requested protocol version. The engine uses its own network to resolve and mount the export, including for containers on an internal bridge or with `--network none`. Networked native containers use `nsenter` from util-linux for this step. Read-only settings and volume subpaths apply to both running containers and offline `docker cp` operations.

Use `docker top` to list processes and `docker stats` to read CPU, memory and PID counters from the workload's delegated cgroup v2 hierarchy. Native health checks additionally require `cgroup.kill`. Use `docker diff` to list changes to the persistent filesystem before startup, while running or paused, and after exit.

## Linux QEMU runtime

On Linux the native Engine serves the Docker socket and starts a dedicated QEMU guest for each workload by default. Select `codeyard-runtime run --shared` or the Docker label `io.codeyard.runtime=shared` to run multiple containers in one guest. Shared containers have separate writable roots and can attach the same named volume concurrently. For shared directory bind mounts on Linux, install `diod` on the host. Each attachment uses a private virtio serial stream. Both read-write and read-only directory mounts work while other containers are running, including with `--network none`. The default socket is under `$XDG_DATA_HOME/Codeyard/runtime` or `~/.local/share/Codeyard/runtime`. Set `CODEYARD_RUNTIME_STORE` to select another store.

Linux guests boot Alpine’s LTS kernel. QEMU attaches the kernel modules as a read-only SCSI disk, separate from the workload’s root and volume disks.

The Linux amd64 package includes x86-64 Engine and Compose executables and a dedicated x86-64 guest for amd64 images. Fresh registry pulls default to amd64. The bundled offline Alpine image retains its arm64 identity. Use `docker run --platform linux/amd64 --label io.codeyard.runtime=dedicated busybox:1.37 uname -m` to run one. The launcher selects KVM on a matching host with read/write access to `/dev/kvm`, and QEMU TCG otherwise. Shared workloads, BuildKit workers and dedicated arm64 images use the arm64 guest. Set `CODEYARD_RUNTIME_ARCH=amd64` to cross-build the package.

To verify an amd64 bundle, run `scripts/test-linux-runtime-amd64.sh RUNTIME_DIRECTORY` on Linux. The test checks the default pull architecture, guest CPU, exec, restart and volume persistence.

Install the system CA certificates, Python 3, GNU cpio, e2fsprogs and `qemu-system-aarch64`. The amd64 package also uses `qemu-system-x86_64`. To build from source, install the Go version in `runtime/go.mod`, curl, shasum, bsdtar and squashfs-tools, then run:

```sh
scripts/build-linux-runtime.sh
target/codeyard-runtime-linux/codeyard-runtime run --network none alpine uname -m
scripts/test-linux-runtime.sh target/codeyard-runtime-linux
scripts/test-runtime-buildkit.sh target/codeyard-runtime-linux/codeyard-runtime-engine --buildx
scripts/test-runtime-amd64.sh target/codeyard-runtime-linux/codeyard-runtime-engine --build
python3 scripts/test_runtime_kubernetes.py target/codeyard-runtime-linux/codeyard-runtime
```

To create DEB and RPM installers from that build, install nFPM v2 and run:

```sh
scripts/package-linux-runtime.py target/codeyard-runtime-linux target/runtime-packages
```

The packager reads the architecture from the Engine and client executables. It installs the runtime under `/usr/lib/codeyard-runtime` and provides `/usr/bin/codeyard-runtime` on the command path. On Ubuntu, install the matching file with `sudo apt install ./codeyard-runtime-0.13.2-arm64.deb`. On Fedora, use `sudo dnf install ./codeyard-runtime-0.13.2-arm64.rpm`. Use the `amd64` artifact for an x86-64 host. Run `codeyard-runtime run --network none alpine uname -m` as your regular user after installing. The package includes Compose, Buildx and Docker CLI. Commands such as `codeyard-runtime ps` and `codeyard-runtime context` use the client beside the engine.

The Linux launcher supports arm64 and amd64 registry images and the bundled arm64 Alpine image, persistent writable roots, directory bind mounts, named ext4 volumes, offline networking, NAT and loopback TCP and UDP publishing. Append `/udp` to a mapping such as `-p 5353:5353/udp`. TCP and UDP services can use the same host port. Local HTTPS can reach HTTP services through a published port or directly through a container TCP port using the runtime CA. Run commands in a running Linux container with `codeyard-runtime exec`, including `-i` for piped input and `-it` for a terminal. Docker stats reports workload CPU, memory and process counts. Both operations use a private virtio serial port independent of guest networking. On Linux a dedicated container can join multiple named IPv4 project bridges. The Engine switches Ethernet frames separately for each bridge, publishes container names and aliases to its members, and keeps outbound NAT on a separate interface. On Linux arm64, the Engine build endpoint builds Dockerfiles with BuildKit and keeps its cache across builds. The buildx `docker-container` driver can also build and load arm64 images into the local store with `--load`. The Linux integration test boots real guests and exercises the CLI and Engine socket.

## Local Kubernetes

Open **Containers → Kubernetes** to start or stop the local cluster, copy its kubeconfig path, or show pods across all namespaces. **Delete cluster** asks for confirmation before removing the cluster disk and credentials.

`codeyard-runtime k8s start` starts a dedicated single-node k3s VM with two CPUs and 3 GiB of memory. It waits for the node and default service account, then prints the path to a private kubeconfig for the `codeyard` context. If startup times out, the error includes the last readiness check. If the VM exits during startup, the error includes its exit code. The API listens on a host loopback port on Apple Silicon and Linux arm64. The Linux QEMU cluster stores images and cluster state on a sparse 8 GiB ext4 disk. TCP LoadBalancer Services also listen on loopback at their service port while that port is available. Use `kubectl --kubeconfig "$(codeyard-runtime k8s kubeconfig)" get nodes` or the included `codeyard-runtime k8s kubectl get nodes` command. `k8s stop` preserves the cluster disk, `k8s status` reports the VM state, and `k8s delete` removes the cluster and its local credentials.

## Linux machines

`codeyard-runtime machine create dev --distro ubuntu` creates a persistent, dedicated Linux VM. The available distributions are Alpine (default), Ubuntu and Debian. Use `machine shell dev` for an interactive shell or `machine exec dev COMMAND` for scripts. `machine list --json` reports the distribution and state. `machine stop dev` and `machine start dev` preserve the filesystem. `machine delete dev` removes the instance and its disk.

Use `machine create dev --distro alpine --init openrc` for an Alpine machine with OpenRC. Initial setup downloads the OpenRC package from the Alpine repositories. Manage services with `machine exec dev rc-service NAME start` and enable them at boot with `machine exec dev rc-update add NAME default`. Machine startup waits for the default runlevel, and an orderly stop runs the shutdown runlevel. Each boot gets a fresh `/run` while service configuration persists on the machine disk.

For Debian or Ubuntu, use `machine create dev --distro debian --init systemd` or select `--distro ubuntu`. The first boot installs systemd from the distribution repositories if needed. Systemd runs as PID 1 in the machine's PID namespace and manages service cgroups. Use `machine exec dev systemctl enable --now NAME.service` to start a unit and enable it for subsequent boots. `machine stop dev` asks systemd to stop its units before the VM exits. Creation and startup return when systemd finishes its initial jobs, including when a unit leaves the machine in the degraded state. To inspect startup failures, use `machine exec dev systemctl --failed` and `machine exec dev journalctl -b -u NAME.service`.

For a regular login, use `codeyard-runtime machine create dev --distro ubuntu --user devuser`. The runtime creates the account in the selected distribution or reuses its existing regular account with the matching home directory. Both `machine shell` and `machine exec` start as that user in `/home/devuser`. The home is stored on the machine disk. Omitting `--user` keeps the root login. Add `--sudo` to `--user LOGIN` when that account should have passwordless administrative access inside its machine. Setup installs sudo from the distribution repositories if needed, so the first setup can require network access.

Use `machine create dev --distro ubuntu --share-home` to mount your host home read-write at the same absolute path. With a non-root host account, the login defaults to the host username and uses the host UID and primary GID. You can choose another guest login with `--user`. The machine shell starts in the shared home. Files you create or remove there affect the host immediately and survive machine deletion.

## Build and test

On Apple Silicon with Xcode Command Line Tools:

```sh
scripts/build-macos-runtime.sh
python3 scripts/test-macos-runtime.py target/codeyard-runtime/codeyard-runtime --registry
python3 scripts/test-macos-runtime-compose.py target/codeyard-runtime/codeyard-runtime
python3 scripts/test-macos-runtime-build.py target/codeyard-runtime/codeyard-runtime
python3 scripts/test-macos-runtime-networks.py target/codeyard-runtime/codeyard-runtime
```

The build verifies the Alpine archives and Compose release against pinned
SHA-256 digests. It uses Go from PATH or fetches a checksum-pinned toolchain.
For a development editor build, run `scripts/build-macos-runtime.sh target/debug`
to place the helpers beside the editor. The macOS bundle script builds and signs
the helpers and includes the Linux boot resources and dependency notices.

## Kiri comparison on Apple Silicon and Linux ARM64

The December 3, 2026 comparison uses Kiri's published feature list at commit `3d2fe2a4`. Live checks below ran with disposable Codeyard stores on an Apple Silicon Mac and a Linux ARM64 engine running QEMU. [Kiri feature reference](https://github.com/libracoder/kiri/blob/3d2fe2a458e51bf66c973a5446b5269af7733a7b/docs/features.md)

| Area | Codeyard evidence | Remaining difference or verification |
|---|---|---|
| Host-mode networking | In both VM modes, real HTTP and UDP reached host loopback over IPv4 and IPv6. Starting and stopping a guest service transferred priority. In a dedicated group, the sidecar also retained host loopback access after the network owner stopped, including the same UDP client and host-observed source port. Offline probes stayed isolated. Separate Docker and Compose tests exercised host-to-guest listeners. [TCP](../scripts/test-runtime-vm-host-loopback.py), [UDP](../scripts/test-runtime-vm-host-udp.py), [opposite direction](../scripts/test-runtime-vm-host-ports.py) | **1.** On Mac, dedicated and shared default and project bridges passed IPv4 TCP access to a loopback-only HTTP service. Live tests covered two external networks, revocation of an established connection on final detach, reconnection, opt-out and internal/offline isolation. IPv4 UDP also passed binary datagram, source-port stability, isolation and final-detach checks at the same port as TCP. On external IPv6-enabled project bridges, separate responses from Mac `::1` and `127.0.0.1` verified address-family selection at the same port. Removing the selected IPv6 attachment revoked its TCP and UDP flows while an IPv4 connection survived. [Bridge test](../scripts/test-runtime-bridge-loopback.py) |
| Local HTTP and HTTPS | Live checks exercised certificates, custom hostnames, Compose naming, port selection and bookmarks across rename/restart. [HTTPS test](../scripts/test-runtime-local-https.py) | The shared HTTP/HTTPS router also passed same-port virtual hosts, port-conflict rollback, port swaps and saved settings on both platforms. **2.** The Networks panel configures and disables the router. Linux system CA installation and removal passed live TLS checks on Debian and Fedora. The optional DNS listener passed loopback UDP/TCP and container lifecycle tests on both platforms. A Linux client in an isolated resolver namespace fetched HTTPS by hostname. On Ubuntu, dnsmasq registration enabled a real HTTPS request through the system resolver and preserved unrelated upstream answers during registration and removal. Ubuntu 24.04 systemd-resolved served the same hostnames without DNS registration. Opt-in `.codeyard.local` aliases passed DNS and HTTP/HTTPS tests in both VM modes on both platforms, including stores with earlier `.localhost` certificates. The macOS scoped resolver file passed native DNS client tests. System-wide discovery and macOS user trust remain open. [Trust test](../scripts/test-runtime-domain-trust.py) [Router test](../scripts/test-runtime-domains.py) |
| Terminal and files | Interactive `exec` is available in running containers. On Apple Silicon and Linux ARM64, Docker and Compose can pipe standard input into the initial process of dedicated and shared containers. Tests cover binary echo, EOF, repeated attached starts and two simultaneous attachments to a detached container. On Ubuntu 24.04 ARM64 with runc, the native backend passed the same suite and a binary echo on an internal project bridge. Pass `native` after the runtime directory to repeat the native suite. The dedicated and shared VM backends allocate a controlling terminal for `docker run -it`. Apple Silicon and Linux ARM64 tests exercised input through `/dev/tty`, window resizing, merged output, exit status and graceful stop. [Terminal test](../scripts/test-runtime-container-tty.py) The same terminal test passed with native runc in a privileged Ubuntu 24.04 ARM64 environment. [Container stdin test](../scripts/test-runtime-container-stdin.py) The dashboard acceptance test exercises a real shell, embedded preview, downloading a file to a chosen local folder and opening a container file in the editor. It also searches live container output and filters warning and error messages in the local Logs tab. [Panel test](../crates/app/src/workbench_local_containers_tests.rs) | Apple Silicon containers can explicitly mount the Mac SSH agent for non-root key listing and signing across restart. [SSH agent test](../scripts/test-runtime-macos-ssh-agent.sh) The guest file browser reads directory pages, metadata, symbolic links and byte ranges from running containers, including mounted volumes. [Live file test](../scripts/test-runtime-live-files.py) Finder on Apple Silicon mounted these files read-only over a private Unix socket. [Finder mount test](../scripts/test-runtime-macos-finder.py) |
| Image management | A live OCI image passed commit, archive round-trip, history, metadata and execution checks. The repository also has tests for registry mirrors and pull cancellation. [Image history](../scripts/test-runtime-image-history.py), [mirrors](../scripts/test-runtime-registry-mirrors.sh), [panel](../crates/app/src/workbench_local_containers_tests.rs) | Private registry login, push, pull, managed BuildKit FROM and execution passed with a self-signed certificate on both platforms. Removing the exact-host exception restored TLS rejection. The Images panel edits mirror order and exact-host exceptions. A desktop test on both platforms added and removed an exception and checked real registry authentication. CIDR exceptions passed login, push, pull and managed BuildKit builds for literal IPv4 registry addresses. IPv6 TLS scope passed a separate engine test. [Private registry test](../scripts/test-runtime-private-registry.sh) |
| Docker lifecycle and Compose | The Apple Silicon DMG and ARM64 DEB/RPM packages include Docker CLI 29.9.3, Compose 5.6.0 and Buildx 0.38.0. Package tests built and loaded an image, ran a Compose workload through the registered Docker context and preserved existing plugins during setup and removal. [Bundled clients](../scripts/test-runtime-bundled-clients.sh), [plugin registration](../scripts/test-runtime-docker-plugins.sh). Live wait tests cover concurrent waiters, restart and removal in both VM modes. Docker Desktop, both ARM64 shared VM backends and native Linux kept a running sidecar in the old network namespace after its owner restarted. Its loopback listener survived. Restarting the sidecar joined the new owner namespace and restored loopback communication. [Wait](../scripts/test-runtime-wait.py), [peer networks](../scripts/test-runtime-network-peer.sh) | Predeclared dedicated groups passed the same namespace lifetime checks on both platforms, including engine restart, root persistence and execution from a committed image. Dedicated groups also passed ext4 image seeding, read-only and subpath mounts, offline copy, and volume handoff to a different kernel and back. New sidecars can join a running sidecar after its original owner or an intermediate container is removed. Docker Desktop and both ARM64 VM backends passed the same namespace, loopback and resolver-file checks. [Live peer test](../scripts/test-runtime-live-network-peer.sh) Run the live peer test with `ENGINE dedicated alpine standalone` to exercise the first join after startup. On Apple Silicon and Linux ARM64, new dedicated ARM64 application owners accepted the first live join in host, offline, default bridge and named bridge modes. Bridge sidecars retained the owner’s address and accepted TCP connections from a shared VM. Existing standalone owners retain their original root disk and boot path. Docker Desktop and both shared VM runners accepted it and preserved the owner process and its existing TCP listener. [Peer volume test](../scripts/test-runtime-peer-volumes.sh) |
| Other product features | Codeyard has BuildKit, a native builder, Grype scan history, imports, Linux machines, Kubernetes, shared-VM memory reclamation and a macOS menu item. [Linux machines](#linux-machines), [Kubernetes](#local-kubernetes), [desktop workflows](../docs/containers.md) | Guest CPU and memory configuration passed next-boot checks for dedicated and shared VMs on both platforms. The Containers panel saved VM resources, rejected invalid memory sizes and restored platform defaults in desktop tests on both platforms. Guest swap activation, next-boot resizing and disabling passed on both platforms. Persistent container root disks passed grow-only restart tests on both platforms. An Ubuntu ARM64 Xfce panel registered the Linux tray, opened a running Compose container in Codeyard and stopped it after the editor window closed. Cancelling shutdown kept the engine running, and confirming it removed the status item. [Linux tray test](../scripts/test-runtime-linux-tray.py) On Ubuntu 24.04 and Fedora 44 ARM64, upgrading the runtime package from 0.13.2 to a local development candidate preserved dedicated and shared Compose container IDs, both writable root filesystems and a named volume. The test stopped the workloads and engine before upgrading, then restarted the existing containers. [Linux package upgrade test](../scripts/test-runtime-linux-package-upgrade.sh) On Apple Silicon, the Codeyard updater replaced a local 0.13.2 app with a locally signed 0.13.3 candidate from a DMG. Both stopped Compose services restarted with their original IDs, writable files and named-volume data. To repeat, set `CODEYARD_TEST_PREVIOUS_DMG` and `CODEYARD_TEST_CANDIDATE_DMG` to absolute paths and run `cargo test -p app --features gpui/runtime_shaders --bin codeyard update_mac_runtime_data_survives_bundle_replacement -- --ignored --nocapture`. [Root disk test](../scripts/test-runtime-vm-root-disk.py) [VM settings test](../scripts/test-runtime-vm-settings.py) |

Kiri Share, Windows/WSL2 and Intel Mac are deferred. Physical USB handoff on Mac remains pending a suitably signed application and a test device. The Linux acceptance environment here covers ARM64. Linux amd64 packaging and native-host confinement require separate evidence.

## Live container files in Finder

On macOS the engine mounts running containers at `~/Codeyard/Containers`, with one directory per container name. Open this folder in Finder with **Go → Go to Folder**. Files and mounted volumes reflect guest changes, links resolve within their container, and the view is read-only. Removing or stopping a container removes its directory. The engine unmounts the view on shutdown.

For a separate runtime store, set `CODEYARD_FINDER_DIR` to an absolute mount point under a private directory owned by your account before starting the engine. The engine leaves existing filesystems and directories containing user files in place. Finder metadata files such as `.DS_Store` may remain beneath the mount. The standard store creates its private parent if needed.

## Linux desktop tray

Starting the runtime in a graphical session adds a status item on desktops with a compatible tray. The menu shows running containers grouped by Compose project. It can open a container in Codeyard, stop a workload or shut down the engine after confirmation. The editor uses the existing container environments preference. Install the Codeyard editor on `PATH` or beside the runtime helper to open container details from the menu.

The Linux runtime packages recommend the GTK 3 Python bindings and Ayatana AppIndicator. Headless sessions can run the same engine without these packages. The desktop acceptance test uses Xfce, Xvfb, Openbox, a session D-Bus, AT-SPI, xdotool and Tesseract with English text recognition.

## Mac SSH agent forwarding

Start the engine with an active `SSH_AUTH_SOCK` in its environment. Mount the special source in each container that needs to authenticate. For an image with OpenSSH installed, list the forwarded public keys with:

```sh
docker run --rm --network none \
  -v /run/host-services/ssh-auth.sock:/agent:ro \
  -e SSH_AUTH_SOCK=/agent IMAGE ssh-add -L
```

Each mounted container can ask the host agent to sign with its loaded identities. Key listing, signing and OpenSSH session binding use the private VM channel. Key management requests are rejected. Stopping the workload closes its agent connections.

## VM resource settings

Run `codeyard-runtime vm-settings set --cpus 2 --memory-mib 1152` to save a VM configuration in the selected runtime store’s `vm.json`. Each flag can be set independently. Add `--swap-mib 64` for a temporary 64 MiB disk-backed swap area per VM. Zero disables swap and is the default. A running shared VM keeps its current swap area until shutdown. The dedicated and shared VM runners read it on their next boot. A new container joining an already running shared VM uses that VM’s existing capacity. Docker container limits still apply within the guest.

Use `vm-settings set --disk-gib 4` to request a minimum size for each persistent container root at the next VM boot. Existing data survives growth. Lowering the setting keeps larger disks at their current size. The default is 2 GiB. Named volumes and the temporary shared image cache have their own sizing.

Run `codeyard-runtime vm-settings` to inspect the effective configuration, or `vm-settings reset` to restore the platform defaults. The default is one CPU with 1024 MiB on macOS or 768 MiB on Linux. The CLI accepts up to the host CPU count and at least 512 MiB of RAM. The Kubernetes VM keeps its dedicated sizing. `CODEYARD_VM_CPUS`, `CODEYARD_VM_MEMORY_MIB`, `CODEYARD_VM_SWAP_MIB` and `CODEYARD_VM_DISK_GIB` in the engine’s launch environment take precedence over the saved settings.

## Container lifecycle benchmark

Run `codeyard-runtime bench --network bridge --runs 10` on Apple Silicon or Linux to measure a complete container lifecycle through the selected Codeyard Engine. Each sample creates a container from bundled Alpine, starts `/bin/true`, waits for a successful exit and removes the container. The defaults are the shared VM, offline networking and one unmeasured warm-up. Select `--backend dedicated` or set `--warmup 0` to include the first run. Engine startup is outside the timer. The reported median and p95 cover the complete lifecycle. Add `--json` for individual create, start, wait and remove timings in milliseconds. The start phase ends at the Engine response. Application readiness needs its own workload-specific probe.

On Apple Silicon, run the benchmark against a built bundle. It starts a private
Codeyard engine with a temporary store and shuts it down when finished. It uses
the Docker CLI on PATH or the client bundled in Docker Desktop.

```sh
python3 scripts/benchmark-macos-runtime.py \
  --app target/codeyard-runtime/package/release/Codeyard.app \
  --output target/bench/codeyard.json
```

For a local Docker Desktop comparison, start Desktop, cache the same arm64 image,
and run the same benchmark against its Unix socket after the Codeyard run finishes.

```sh
/Applications/Docker.app/Contents/Resources/bin/docker --context desktop-linux pull --platform linux/arm64 alpine:3.22.8
python3 scripts/benchmark-macos-runtime.py \
  --socket "$HOME/.docker/run/docker.sock" \
  --output target/bench/desktop.json
```

The API path reuses an HTTP connection to create a container, start it, wait for
exit code zero, and remove it. The CLI path times a fresh Docker client process
running `run --rm alpine:3.22.8 true` against the same socket. Both paths use the
engine's default networking. Engine startup and image pulls precede the
measurements. Each path has three warm-ups and 30 sequential timed runs by
default. The JSON includes all samples in milliseconds, per-request API timings,
the median and nearest-rank p95 and p99. With 30 timed runs, p99 is the slowest sample.

Pass `--idle` with a private app bundle to record the socket owner’s resident memory after the shared guest retires and the first lifecycle that wakes it. The [December 2 M4 Pro baseline](../perf/runtime-codeyard-shared-idle-macos.json) includes one fresh-store sample, one wake-up and 30 warm runs per path.

Measured on 2026-12-01 with an Apple M4 Pro, macOS 27.0.1 and Docker CLI 29.9.1.

| Engine and raw samples | Engine API p50 (ms) | p99 (ms) | Docker CLI p50 (ms) | p99 (ms) |
|---|---:|---:|---:|---:|
| [Codeyard Runtime, shared VM](../perf/runtime-codeyard-shared-default-macos.json) | 29.83 | 42.80 | 82.10 | 88.04 |
| [Kiri 0.3.0](../perf/runtime-kiri-macos.json) | 28.50 | 47.17 | 41.02 | 90.01 |
| [Docker Desktop 4.96.0 (243774)](../perf/runtime-docker-desktop-macos.json) | 127.10 | 142.52 | 192.59 | 203.11 |

The three engines above ran sequentially with the same benchmark. Kiri ran from
its release disk image with a separate data store and Docker socket. Its own
published results use a separate measurement setup. On Codeyard, the median
API wait for the Alpine process was 20.0 ms. Individual request samples are
included in the linked JSON.

Earlier dedicated-VM measurements on this Mac are available for the
[APFS template](../perf/runtime-codeyard-template-macos.json) and
[pre-template engine](../perf/runtime-codeyard-macos.json). Their API medians
were 784.6 ms and 3903.3 ms respectively.

Both offline modes below used the same bundled Apple Silicon build, Docker client,
image, loopback-only network and automatic removal. Each API measurement
registered a waiter before starting the container and ended after removal.
Reproduce by adding `--mode offline` or `--mode shared` to the benchmark.
The shared mode warms the VM and image before the timed samples.

| Mode and raw samples | Engine API p50 (ms) | p99 (ms) | Docker CLI p50 (ms) | p99 (ms) |
|---|---:|---:|---:|---:|
| [dedicated](../perf/runtime-codeyard-dedicated-offline-macos.json) | 523.5 | 543.0 | 562.6 | 634.1 |
| [shared](../perf/runtime-codeyard-shared-offline-macos.json) | 24.4 | 26.2 | 72.3 | 75.2 |
