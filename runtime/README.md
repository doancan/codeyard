# Codeyard Runtime on Apple Silicon

On Apple Silicon with macOS 13 or later, enable `modules.containers.enabled` in Codeyard Settings and open **View:
Containers**. Open **Container actions…** and choose **Run with Codeyard
Runtime…** to run an image such as `alpine echo hello`. Choose **Start Compose
Project** in a folder containing a Compose file to start its services.
**Show Compose Services**, **Show Compose Logs**, and **Stop Compose Project**
operate on that project. In the Compose inventory, each project row has its own Start and Stop controls. Command output appears in Output.

## Command line

The runner is `Codeyard.app/Contents/MacOS/codeyard-runtime`. These examples
use its short name. The application bundles the engine, Alpine 3.22.8 arm64
filesystem and Compose client. Public registry pulls require internet access.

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
preserves the currently selected Docker context. The socket is private to the current user.

```sh
codeyard-runtime context
docker --context codeyard run --rm alpine echo hello
```

## Multiple windows and the shared guest

Editor windows for the same store use one per-user background engine and one macOS menu bar item. Closing the editor leaves containers running. The menu shows the current inventory, opens container details in Codeyard, and can stop containers or shut down the engine.

New containers and Compose projects use a shared Linux VM by default. A project with existing dedicated containers keeps using the dedicated backend. To select a dedicated VM explicitly, use `codeyard-runtime run --dedicated` or the Docker label `io.codeyard.runtime=dedicated`.

The shared guest uses runc and a private writable OverlayFS root for each container. Short-lived, auto-removed jobs have a 64 MiB temporary writable layer. Retained containers have a persistent ext4 upper layer. The guest caches up to 384 MiB of unpacked registry images in memory and shuts down after one minute without a workload. Each container currently has a 128 MiB memory limit and a 128-process limit.

Each project bridge has its own Linux network namespace. Service names and aliases resolve within the project, outgoing IPv4 traffic uses NAT and published TCP ports listen on macOS loopback. Bind mounts expose individual host directories through VirtioFS. Named volumes share an ext4 disk between containers in the guest. A dedicated VM can attach the same disk after the shared guest releases its last mount.

```sh
codeyard-runtime run -d --name web -p 8080:80 busybox:1.37 httpd -f -p 80
codeyard-runtime run --network none alpine echo offline
codeyard-runtime run --dedicated alpine echo dedicated
```

The detached command prints the container ID, which appears in every editor window using this store. The existing `run --shared` shorthand selects the shared guest with offline networking unless a network is supplied explicitly.

The container detail view refreshes logs automatically. Running containers report CPU, memory and process counts through the stats API. The inventory shows allocated disk space and which containers use each image, volume and project network.

## Execution and storage

In dedicated mode, the Swift runner starts one Linux VM per running container using Apple's
Virtualization framework. The Codeyard guest agent starts the image's command
with its configured entrypoint, environment, working directory and user. The
Go engine downloads Linux arm64 images and stores verified, flattened image
layers as a read-only disk. Linux performs all extraction. The offline Alpine
image is available as `alpine` and `alpine:3.22.8`.

Foreground `run` registers a managed container and automatically removes it at exit.
Its logs, running state and stop action are available to other windows and API clients.
Use `run -d --name NAME IMAGE COMMAND` to detach. API-managed containers retain
their own ext4 disk until removed. On APFS, the first new managed root in a
runtime store prepares an empty 2 GiB ext4 template in a short-lived Linux VM.
The runner publishes it after formatting succeeds. Each new root gets a private
copy-on-write clone. Filesystems without clone support use the sparse disk and
guest formatting path. Existing roots reopen directly. Named volumes use separate 2 GiB sparse ext4 disks. Bind mounts share an
explicit absolute host directory over VirtioFS. The runtime store defaults to
`~/Library/Application Support/Codeyard/runtime`. Set `CODEYARD_RUNTIME_STORE`
to an absolute directory to use a separate store.

A dedicated VM has one CPU, 1 GiB of memory and an outbound NAT interface. Published TCP
ports bind to IPv4 loopback. Each Compose project network has a separate
Ethernet switch, with service names and aliases supplied via a read-only hosts
file.

The Docker API subset covers image pulls and inspection, container
creation, start, logs, wait, stop and removal, registry authentication, image tagging and push, project networks, and named
volumes. Compose projects using prebuilt Linux arm64 images can use these
operations. The Compose client can build Linux arm64 images from Dockerfiles. The Engine build endpoint runs upstream BuildKit inside a managed VM with persistent cache. An external Compose client with buildx can use its docker-container builder and load the resulting images directly into Codeyard. Run `codeyard-runtime exec -it NAME /bin/sh` for an interactive shell, or choose **Terminal** or **Open files** in the container detail view. Shared containers can join multiple Compose bridges at creation. On each attached project network, services resolve by alias and by `<service>.<project>.codeyard`. These names resolve inside the guest. For published ports, the detail view opens `http://<service>.<project>.localhost:<port>` in browsers with localhost subdomain support. The numeric loopback binding is also displayed. Dedicated containers use a single network. Custom IPAM is unsupported.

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

## Container lifecycle benchmark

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
