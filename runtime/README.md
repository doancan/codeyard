# Codeyard Runtime on Apple Silicon

On Apple Silicon with macOS 13 or later, enable `modules.containers.enabled` in Codeyard Settings and open **View:
Containers**. Open **Container actions…** and choose **Run with Codeyard
Runtime…** to run an image such as `alpine echo hello`. Choose **Start Compose
Project** in a folder containing a Compose file to start its services.
**Show Compose Services**, **Show Compose Logs**, and **Stop Compose Project**
operate on that project. Command output appears in Output.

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
start the API in the foreground with `codeyard-runtime serve` or use the daemon
started by Compose. The socket is private to the current user.

```sh
docker -H "unix://$HOME/Library/Application Support/Codeyard/runtime/docker.sock" run --rm alpine echo hello
```

## Multiple windows and the shared guest preview

Editor windows for the same runtime store connect to one per-user background
engine over its private Unix socket. Closing an editor leaves API-managed
containers running. Stopping a container from another window affects the same
container. Different runtime stores have independent engines and inventories.
The macOS app displays one Codeyard Runtime menu bar item per running store.
It lists managed containers, groups Compose services by project, opens their
details in Codeyard and stops individual containers. Opening the menu reads
engine metadata while an idle guest stays asleep. Shutting down the runtime
asks for confirmation and checks that the running container list still matches.
Quitting the editor keeps the menu available.

Short offline jobs can opt into one warm Linux VM per engine. The guest opens
the bundled Alpine image once. Each job uses runc, a private writable OverlayFS
layer, separate PID, mount and network namespaces, a 128 MiB memory limit, a
128-process limit and a 64 MiB temporary writable layer. The guest is released
after one minute without a job. These jobs share a Linux kernel. The dedicated
VM path remains the default for general workloads including Compose projects.

```sh
codeyard-runtime run --shared alpine echo hello
codeyard-runtime run --shared -d alpine sleep 300
```

The detached command prints the container ID. It appears in the local Containers
panel in every window using this store and is automatically removed on exit.
In the editor's **Run with Codeyard Runtime…** command, enter
`--shared -d alpine sleep 300`. With a Docker CLI connected to Codeyard, the
equivalent command is `docker run --rm -d --network none --label
io.codeyard.runtime=shared alpine sleep 300`. This preview accepts the bundled
Alpine image, a command and arguments, with loopback networking and ephemeral
storage. Use the dedicated mode for published ports, custom environments,
named volumes, host mounts or a persistent writable root.

## Execution and storage

In dedicated mode, the Swift runner starts one Linux VM per running container using Apple's
Virtualization framework. The Codeyard guest agent starts the image's command
with its configured entrypoint, environment, working directory and user. The
Go engine downloads Linux arm64 images and stores verified, flattened image
layers as a read-only disk. Linux performs all extraction. The offline Alpine
image is available as `alpine` and `alpine:3.22.8`.

Foreground `run` has an ephemeral writable root. API-managed containers retain
their own ext4 disk until removed. On APFS, the first new managed root in a
runtime store prepares an empty 2 GiB ext4 template in a short-lived Linux VM.
The runner publishes it after formatting succeeds. Each new root gets a private
copy-on-write clone. Filesystems without clone support use the sparse disk and
guest formatting path. Existing roots reopen directly. Named volumes use separate 2 GiB sparse ext4
disks and can be attached to one running VM at a time. Bind mounts share an
explicit absolute host directory over VirtioFS. The runtime store defaults to
`~/Library/Application Support/Codeyard/runtime`. Set `CODEYARD_RUNTIME_STORE`
to an absolute directory to use a separate store.

A VM has one CPU, 1 GiB of memory and an outbound NAT interface. Published TCP
ports bind to IPv4 loopback. Each Compose project network has a separate
Ethernet switch, with service names and aliases supplied via a read-only hosts
file.

The Docker API subset covers public image pulls and inspection, container
creation, start, logs, wait, stop and removal, project networks, and named
volumes. Compose projects using prebuilt Linux arm64 images can use these
operations. BuildKit, Dockerfile builds, interactive TTYs, exec into a running
container, custom IPAM and multiple networks per container are outside this
version's coverage.

## Build and test

On Apple Silicon with Xcode Command Line Tools:

```sh
scripts/build-macos-runtime.sh
python3 scripts/test-macos-runtime.py target/codeyard-runtime/codeyard-runtime --registry
python3 scripts/test-macos-runtime-compose.py target/codeyard-runtime/codeyard-runtime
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
the median and the nearest-rank p99 (the slowest sample for 30 runs).

Measured on 2026-12-01 with an Apple M4 Pro, macOS 27.0.1 and Docker CLI 29.9.1.

| Engine and raw samples | Engine API p50 (ms) | p99 (ms) | Docker CLI p50 (ms) | p99 (ms) |
|---|---:|---:|---:|---:|
| [Codeyard Runtime, APFS template](../perf/runtime-codeyard-template-macos.json) | 784.6 | 803.9 | 829.3 | 883.7 |
| [Codeyard Runtime, before template](../perf/runtime-codeyard-macos.json) | 3903.3 | 3935.6 | 3950.2 | 3983.9 |
| [Docker Desktop 4.96.0 (243774)](../perf/runtime-docker-desktop-macos.json) | 127.1 | 142.4 | 182.0 | 237.4 |

The first API lifecycle in the fresh template-enabled store took 4880 ms, including
one-time template generation. Subsequent containers still boot a separate Linux VM.

Both offline modes below used the same bundled Apple Silicon build, Docker client,
image, loopback-only network and automatic removal. Each API measurement
registered a waiter before starting the container and ended after removal.
Reproduce by adding `--mode offline` or `--mode shared` to the benchmark.
The shared mode warms the VM and image before the timed samples.

| Mode and raw samples | Engine API p50 (ms) | p99 (ms) | Docker CLI p50 (ms) | p99 (ms) |
|---|---:|---:|---:|---:|
| [dedicated](../perf/runtime-codeyard-dedicated-offline-macos.json) | 523.5 | 543.0 | 562.6 | 634.1 |
| [shared](../perf/runtime-codeyard-shared-offline-macos.json) | 24.4 | 26.2 | 72.3 | 75.2 |
