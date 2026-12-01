#!/usr/bin/env bash
# Prepare the host runner and pinned arm64 Linux boot resources for bundling.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/codeyard-runtime}"
mkdir -p "$out/cache" "$out/guest"
out=$(cd "$out" && pwd)
tmp=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
base=https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/aarch64
iso=alpine-virt-3.22.8-aarch64.iso
root=alpine-minirootfs-3.22.8-aarch64.tar.gz
fetch() {
    local name=$1 hash=$2 url=${3:-$base/$1}
    if ! (cd "$out/cache" && echo "$hash  $name" | shasum -a 256 -c - >/dev/null 2>&1); then
        curl --fail --silent --show-error --location --retry 3 "$url" -o "$tmp/$name"
        (cd "$tmp" && echo "$hash  $name" | shasum -a 256 -c -)
        mv "$tmp/$name" "$out/cache/$name"
    fi
}
fetch "$iso" dd3cec79d32a726d40bace8fc97c2d04f58d7da9dd9084e62a817ed6228181b7
fetch "$root" 36091efacd083c1cf5a8c837272530bff4fc72db1fbfdef559f52de0d890bca4
# Files and terminals in a local container must work even when its network is disabled.
agent=codeyard-agent-aarch64-unknown-linux-musl
mkdir -p "$out/agents"
if [ -f "${AGENTS_DIR:-target/agents}/$agent" ]; then
    cp "${AGENTS_DIR:-target/agents}/$agent" "$out/agents/$agent"
else
    fetch "$agent" d5a8258ea79db7d151298d1cb21959bc7d457929b7e5d2f5f26c3a04ed79aa6d "https://github.com/doancan/codeyard/releases/download/v0.13.2/$agent"
    cp "$out/cache/$agent" "$out/agents/$agent"
fi
compose_base=https://github.com/docker/compose/releases/download/v5.6.0
fetch docker-compose-v5.6.0 bd714a42b46e51757fc1121085b3096b9064e3f80d3ca5a991e33f44df4f43c9 "$compose_base/docker-compose-darwin-aarch64"
fetch compose-LICENSE-v5.6.0 58d1e17ffe5109a7ae296caafcadfdbe6a7d176f0bc4ab01e12a689b0499d8bd https://raw.githubusercontent.com/docker/compose/v5.6.0/LICENSE
fetch compose-sbom-v5.6.0.json f7126f20463a335cd3e49b196ec3ecb178c1688d2dfb0f76c2db1a50dc0f9f01 "$compose_base/docker-compose-darwin-aarch64.sbom.json"
cp "$out/cache/compose-LICENSE-v5.6.0" "$out/cache/compose-sbom-v5.6.0.json" "$out/guest/"
cp "$out/cache/docker-compose-v5.6.0" "$out/codeyard-compose"
chmod 755 "$out/codeyard-compose"
codesign --force --sign - "$out/codeyard-compose"
tar -xf "$out/cache/$iso" -C "$tmp" boot/vmlinuz-virt boot/initramfs-virt boot/modloop-virt
python3 - "$tmp/boot/vmlinuz-virt" "$out/guest/Image" <<'PY'
import gzip, pathlib, struct, sys
kernel = pathlib.Path(sys.argv[1]).read_bytes()
offset, length = struct.unpack_from("<II", kernel, 8)
if kernel[4:8] != b"zimg" or kernel[24:28] != b"gzip":
    raise SystemExit("Unexpected EFI zboot kernel format")
image = gzip.decompress(kernel[offset:offset+length])
if image[56:60] != b"ARM\x64":
    raise SystemExit("Missing arm64 Image header")
pathlib.Path(sys.argv[2]).write_bytes(image)
PY
if command -v go >/dev/null; then
    go_bin=$(command -v go)
else
    toolchain=go1.27.4.darwin-arm64.tar.gz
    fetch "$toolchain" 91a44a2b8a716600ad94a4f143e156116620db8828086a6e3602291be9bd0bb4 "https://dl.google.com/go/$toolchain"
    tar -xf "$out/cache/$toolchain" -C "$tmp"
    go_bin="$tmp/go/bin/go"
fi
(cd runtime/guest && CGO_ENABLED=0 GOOS=linux GOARCH=arm64 "$go_bin" build -mod=readonly -trimpath -ldflags="-s -w" -o "$tmp/codeyard-agent" .)
PATH="$(dirname "$go_bin"):$PATH" python3 scripts/database-driver-licenses.py --runtime "$out/guest/guest-agent-notices.txt"
tar -xOf "$out/cache/$root" ./lib/apk/db/installed > "$out/guest/alpine-package-manifest"
cp runtime/macos/SOURCES "$out/guest/SOURCES"
(cd runtime/engine && CGO_ENABLED=0 GOOS=darwin GOARCH=arm64 "$go_bin" build -mod=readonly -trimpath -ldflags="-s -w" -o "$out/codeyard-runtime-engine" .)
PATH="$(dirname "$go_bin"):$PATH" python3 scripts/database-driver-licenses.py --runtime-engine "$out/guest/engine-notices.txt"
mkdir -p "$tmp/mkfs"
for pkg in e2fsprogs-1.47.2-r2 e2fsprogs-libs-1.47.2-r2 libcom_err-1.47.2-r2 libblkid-2.41.6-r1 libuuid-2.41.6-r1; do
    tar -xOf "$out/cache/$iso" "apks/aarch64/$pkg.apk" | tar -xf - -C "$tmp/mkfs" --exclude '.*'
done
runc_url=https://github.com/opencontainers/runc/releases/download/v1.6.0
fetch runc-v1.6.0-arm64 604f08e0fabd63a58853210cee48f1edd16aa79bbef15a1a7d8f07f9f4fe2f72 "$runc_url/runc.arm64"
fetch runc-LICENSE-v1.6.0 552a739c3b25792263f731542238b92f6f8d07e9a488eae27e6c4690038a8243 https://raw.githubusercontent.com/opencontainers/runc/v1.6.0/LICENSE
fetch runc-NOTICE-v1.6.0 e94a9789f41c5c3d6f74212571e6f44367de88269f1ce9c32f26c1b67eec6e7f https://raw.githubusercontent.com/opencontainers/runc/v1.6.0/NOTICE
cp "$out/cache/runc-LICENSE-v1.6.0" "$out/cache/runc-NOTICE-v1.6.0" "$out/guest/"
cp "$out/cache/runc-v1.6.0-arm64" "$tmp/runc"
chmod 755 "$tmp/runc"
# Load the OCI helper only in a shared guest.
(cd "$tmp" && tar --format=newc --uid 0 --gid 0 -cf "$out/guest/shared-initramfs" runc)
cp runtime/macos/dhcp "$tmp/codeyard-dhcp"
chmod 755 "$tmp/codeyard-dhcp"
cp runtime/macos/init "$tmp/codeyard-init"
chmod 755 "$tmp/codeyard-init"
cp "$out/cache/$root" "$tmp/alpine.tar.gz"
cp "$out/cache/$root" "$out/guest/alpine.tar.gz"
(cd "$tmp" && tar --format=newc --uid 0 --gid 0 -cf overlay -C boot modloop-virt -C .. mkfs codeyard-init codeyard-dhcp codeyard-agent alpine.tar.gz)
cat "$tmp/boot/initramfs-virt" > "$tmp/initramfs"
padding=$(( (4 - $(stat -f %z "$tmp/initramfs") % 4) % 4 ))
dd if=/dev/zero bs=1 count="$padding" 2>/dev/null >> "$tmp/initramfs"
cat "$tmp/overlay" >> "$tmp/initramfs"
mv -f "$tmp/initramfs" "$out/guest/initramfs"
xcrun swiftc -O -target arm64-apple-macos11 -framework Virtualization runtime/macos/*.swift -o "$out/codeyard-runtime"
codesign --force --sign - --entitlements runtime/macos/virtualization.entitlements "$out/codeyard-runtime"
