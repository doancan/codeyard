#!/usr/bin/env bash
# Prepare the host runner and pinned arm64 Linux boot resources for bundling.
set -euo pipefail
cd "$(dirname "$0")/.."
target_os=${CODEYARD_RUNTIME_TARGET_OS:-darwin}
archive_tool=tar
if [[ $target_os == linux ]]; then
    archive_tool=${BSDTAR:-bsdtar}
fi
out="${1:-target/codeyard-runtime}"
mkdir -p "$out/cache" "$out/guest"
out=$(cd "$out" && pwd)
tmp=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
base=https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/aarch64
flavor=virt
iso_hash=dd3cec79d32a726d40bace8fc97c2d04f58d7da9dd9084e62a817ed6228181b7
if [[ $target_os == linux ]]; then
    flavor=lts
    iso=alpine-standard-3.22.8-aarch64.iso
    iso_hash=f61e76fcbe477597d9eae61f7ad539c1120fdd197c46f7eca00b8a9cccc9d54f
else
    iso=alpine-virt-3.22.8-aarch64.iso
fi
root=alpine-minirootfs-3.22.8-aarch64.tar.gz
fetch() {
    local name=$1 hash=$2 url=${3:-$base/$1}
    if ! (cd "$out/cache" && echo "$hash  $name" | shasum -a 256 -c - >/dev/null 2>&1); then
        curl --fail --silent --show-error --location --retry 3 "$url" -o "$tmp/$name"
        (cd "$tmp" && echo "$hash  $name" | shasum -a 256 -c -)
        mv "$tmp/$name" "$out/cache/$name"
    fi
}
fetch "$iso" "$iso_hash"
fetch "$root" 36091efacd083c1cf5a8c837272530bff4fc72db1fbfdef559f52de0d890bca4
# Files and terminals in a local container must work even when its network is disabled.
mkdir -p "$out/agents"
bundle_agent() {
    local agent=codeyard-agent-$1-unknown-linux-musl
    if [[ -f "${AGENTS_DIR:-target/agents}/$agent" ]]; then
        cp "${AGENTS_DIR:-target/agents}/$agent" "$out/agents/$agent"
    else
        fetch "$agent" "$2" "https://github.com/doancan/codeyard/releases/download/v0.13.2/$agent"
        cp "$out/cache/$agent" "$out/agents/$agent"
    fi
}
bundle_agent aarch64 d5a8258ea79db7d151298d1cb21959bc7d457929b7e5d2f5f26c3a04ed79aa6d
if [[ $target_os == linux && ${CODEYARD_RUNTIME_ARCH:-arm64} == amd64 ]]; then
    bundle_agent x86_64 80a8ce559a329bb372ea97c18a8a0f49d35ffe21fce87527d59bdc538fe27d8c
fi
compose_base=https://github.com/docker/compose/releases/download/v5.6.0
case "$target_os/${CODEYARD_RUNTIME_ARCH:-arm64}" in
    darwin/arm64)
        compose_asset=darwin-aarch64
        compose_sha=bd714a42b46e51757fc1121085b3096b9064e3f80d3ca5a991e33f44df4f43c9
        sbom_sha=f7126f20463a335cd3e49b196ec3ecb178c1688d2dfb0f76c2db1a50dc0f9f01
        cli_os=mac
        cli_sha=79145e169bca0b9571d02de8e1cd311a36e0e8fdb4599b6661a87b1bb3afbe13
        buildx_sha=85989b895add5f119c1ccf8eada2f6892fc33ccf16bd8917638eae404ef26344
        buildx_sbom=0a31a8add418b50c5676c11e7aa136cd1fbffd735d53ca1c8b95caec7b452a11
        ;;
    linux/arm64)
        compose_asset=linux-aarch64
        compose_sha=733ec76717ceb59052a9609b9dadfb523b2df8eab57a54212872d10a58078ea2
        sbom_sha=1d175d10f692c0267d82b7a95683c06835e8df9d3aac46b806690b100cef02bb
        cli_os=linux
        cli_sha=1b27fd739378ef938401e81ce5afb73b7ad7432d4f598814a9ff5f826bb464d2
        buildx_sha=38e890e1a162bfdbf32fbe91404991dc4fc28e55b0de901b34374a061bab4d2c
        buildx_sbom=218ccf2afe76c712bd15f65c6512c9dfc3a8545675fc927cba5ac55df225bd61
        ;;
    linux/amd64)
        compose_asset=linux-x86_64
        compose_sha=40343e21ca777173e69cff5dbafeb37c6f81f3b0d57d9e597f036e95eb63e76a
        sbom_sha=e07ce82c90ce85c9cf8d76175477cdd40492d1ec73360dca03da1d6e203de46b
        cli_os=linux
        cli_sha=3fb5d1f13014c18cc54945bc177c58a9056a482dada031e17d12cf2e6922c973
        buildx_sha=4fe4cc38adf48169132749b6ca22a990928db0118e3407584ee553723115d287
        buildx_sbom=0070168629361f0e35eba2dc72c83bc2b0fc2ab6e01f9987ff7e855928951b58
        ;;
    *) echo "Unsupported runtime build target" >&2; exit 1 ;;
esac
buildx_asset="buildx-v0.38.0.$target_os-${CODEYARD_RUNTIME_ARCH:-arm64}"
buildx_base=https://github.com/docker/buildx/releases/download/v0.38.0
fetch "$buildx_asset" "$buildx_sha" "$buildx_base/$buildx_asset"
fetch "$buildx_asset.sbom.json" "$buildx_sbom" "$buildx_base/$buildx_asset.sbom.json"
fetch buildx-LICENSE-v0.38.0 cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30 https://raw.githubusercontent.com/docker/buildx/v0.38.0/LICENSE
cp "$out/cache/$buildx_asset" "$out/docker-buildx"
chmod 755 "$out/docker-buildx"
cp "$out/cache/$buildx_asset.sbom.json" "$out/cache/buildx-LICENSE-v0.38.0" "$out/guest/"
cli_archive="docker-29.9.3-$compose_asset.tgz"
fetch "$cli_archive" "$cli_sha" "https://download.docker.com/$cli_os/static/stable/${compose_asset#*-}/docker-29.9.3.tgz"
tar -xOf "$out/cache/$cli_archive" docker/docker > "$out/docker"
chmod 755 "$out/docker"
fetch docker-cli-LICENSE-v29.9.3 2d81ea060825006fc8f3fe28aa5dc0ffeb80faf325b612c955229157b8c10dc0 https://raw.githubusercontent.com/docker/cli/v29.9.3/LICENSE
fetch docker-cli-NOTICE-v29.9.3 a8c869fbda819afb8d80e0ac19bac52e766bc6c19cb38cf94f52d64c4be2aab6 https://raw.githubusercontent.com/docker/cli/v29.9.3/NOTICE
cp "$out/cache/docker-cli-LICENSE-v29.9.3" "$out/cache/docker-cli-NOTICE-v29.9.3" "$out/guest/"
fetch "docker-compose-v5.6.0-$compose_asset" "$compose_sha" "$compose_base/docker-compose-$compose_asset"
fetch compose-LICENSE-v5.6.0 58d1e17ffe5109a7ae296caafcadfdbe6a7d176f0bc4ab01e12a689b0499d8bd https://raw.githubusercontent.com/docker/compose/v5.6.0/LICENSE
fetch "compose-sbom-v5.6.0-$compose_asset.json" "$sbom_sha" "$compose_base/docker-compose-$compose_asset.sbom.json"
cp "$out/cache/compose-LICENSE-v5.6.0" "$out/guest/"
cp "$out/cache/compose-sbom-v5.6.0-$compose_asset.json" "$out/guest/compose-sbom-v5.6.0.json"
cp "$out/cache/docker-compose-v5.6.0-$compose_asset" "$out/codeyard-compose"
chmod 755 "$out/codeyard-compose"
if [[ $target_os == darwin ]]; then codesign --force --sign - "$out/codeyard-compose"; fi
"$archive_tool" -xf "$out/cache/$iso" -C "$tmp" "boot/vmlinuz-$flavor" "boot/initramfs-$flavor" "boot/modloop-$flavor"
python3 - "$tmp/boot/vmlinuz-$flavor" "$out/guest/Image" <<'PY'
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
elif [[ $(uname -s) == Darwin && $(uname -m) == arm64 ]]; then
    toolchain=go1.27.4.darwin-arm64.tar.gz
    fetch "$toolchain" 91a44a2b8a716600ad94a4f143e156116620db8828086a6e3602291be9bd0bb4 "https://dl.google.com/go/$toolchain"
    tar -xf "$out/cache/$toolchain" -C "$tmp"
    go_bin="$tmp/go/bin/go"
else
    echo "Install the Go toolchain specified by runtime/go.mod" >&2; exit 1
fi
(cd runtime/guest && CGO_ENABLED=0 GOOS=linux GOARCH=arm64 "$go_bin" build -mod=readonly -trimpath -ldflags="-s -w" -o "$tmp/codeyard-agent" .)
PATH="$(dirname "$go_bin"):$PATH" python3 scripts/database-driver-licenses.py --runtime "$out/guest/guest-agent-notices.txt"
tar -xOf "$out/cache/$root" ./lib/apk/db/installed > "$out/guest/alpine-package-manifest"
cp runtime/macos/SOURCES "$out/guest/SOURCES"
(cd runtime/engine && CGO_ENABLED=0 GOOS="$target_os" GOARCH="${CODEYARD_RUNTIME_ARCH:-arm64}" "$go_bin" build -mod=readonly -trimpath -ldflags="-s -w" -o "$out/codeyard-runtime-engine" .)
PATH="$(dirname "$go_bin"):$PATH" python3 scripts/database-driver-licenses.py --runtime-engine "$out/guest/engine-notices.txt"
mkdir -p "$tmp/mkfs"
for pkg in e2fsprogs-1.47.2-r2 e2fsprogs-libs-1.47.2-r2 libcom_err-1.47.2-r2 libblkid-2.41.6-r1 libuuid-2.41.6-r1; do
    "$archive_tool" -xOf "$out/cache/$iso" "apks/aarch64/$pkg.apk" | "$archive_tool" -xf - -C "$tmp/mkfs" --exclude '.*'
done
runc_url=https://github.com/opencontainers/runc/releases/download/v1.6.0
fetch runc-v1.6.0-arm64 604f08e0fabd63a58853210cee48f1edd16aa79bbef15a1a7d8f07f9f4fe2f72 "$runc_url/runc.arm64"
fetch runc-LICENSE-v1.6.0 552a739c3b25792263f731542238b92f6f8d07e9a488eae27e6c4690038a8243 https://raw.githubusercontent.com/opencontainers/runc/v1.6.0/LICENSE
fetch runc-NOTICE-v1.6.0 e94a9789f41c5c3d6f74212571e6f44367de88269f1ce9c32f26c1b67eec6e7f https://raw.githubusercontent.com/opencontainers/runc/v1.6.0/NOTICE
cp "$out/cache/runc-LICENSE-v1.6.0" "$out/cache/runc-NOTICE-v1.6.0" "$out/guest/"
cp "$out/cache/runc-v1.6.0-arm64" "$tmp/runc"
chmod 755 "$tmp/runc"
# Load the OCI helper only in a shared guest.
(cd "$tmp" && "$archive_tool" --format=newc --uid 0 --gid 0 -cf "$out/guest/shared-initramfs" runc)
cp runtime/macos/dhcp "$tmp/codeyard-dhcp"
chmod 755 "$tmp/codeyard-dhcp"
cp runtime/macos/init "$tmp/codeyard-init"
chmod 755 "$tmp/codeyard-init"
cp "$out/cache/$root" "$tmp/alpine.tar.gz"
cp "$out/cache/$root" "$out/guest/alpine.tar.gz"
# The VM mounts only the module tree. The installation ISO also carries
# firmware for physical machines, which the guest never mounts at /lib/firmware.
pack_linux_modules() {
    local stage=$1 destination=$2
    # Stream the tree to preserve case-distinct module names on macOS hosts.
    mkdir "$stage/empty"
    unsquashfs -no-progress -pf - "$stage/boot/modloop-lts" 'modules/*-lts' |
        mksquashfs "$stage/empty" "$stage/modules.squashfs" -pf - -noappend -all-root -no-xattrs -comp xz -b 1M -no-progress >/dev/null
    mv "$stage/modules.squashfs" "$destination"
}
boot_files=(mkfs codeyard-init codeyard-dhcp codeyard-agent alpine.tar.gz)
if [[ $target_os == linux ]]; then
    pack_linux_modules "$tmp" "$out/guest/modloop-lts"
else
    mv "$tmp/boot/modloop-virt" "$tmp/modloop-virt"
    boot_files+=(modloop-virt)
fi
(cd "$tmp" && "$archive_tool" --format=newc --uid 0 --gid 0 -cf overlay "${boot_files[@]}")
finish_initramfs() {
    local stage=$1 destination=$2 padding
    cat "$stage/boot/initramfs-$flavor" > "$stage/initramfs"
    padding=$(( (4 - $(wc -c < "$stage/initramfs") % 4) % 4 ))
    if (( padding )); then
        dd if=/dev/zero bs=1 count="$padding" 2>/dev/null >> "$stage/initramfs"
    fi
    cat "$stage/overlay" >> "$stage/initramfs"
    mv -f "$stage/initramfs" "$destination"
}
finish_initramfs "$tmp" "$out/guest/initramfs"
if [[ $target_os == linux ]]; then
    # Shared VMs also run amd64 user programs in the arm64 guest.
    if [[ ${CODEYARD_RUNTIME_ARCH:-arm64} == amd64 ]]; then
        x86_base=https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64
        x86_iso=alpine-standard-3.22.8-x86_64.iso
        x86_root=alpine-minirootfs-3.22.8-x86_64.tar.gz
        fetch "$x86_iso" 1b42dcd5607b28e48577b31856d831929172d286c53d61893e3b4b7f1b17e7a3 "$x86_base/$x86_iso"
        fetch "$x86_root" 2d7f46af9b7e86ad64ebeba3fe9b75b62dd5b259e708afb2ab21268f627696e5 "$x86_base/$x86_root"
        x86="$tmp/x86"
        mkdir -p "$x86" "$out/guest/x86_64"
        "$archive_tool" -xf "$out/cache/$x86_iso" -C "$x86" boot/vmlinuz-lts boot/initramfs-lts boot/modloop-lts
        pack_linux_modules "$x86" "$out/guest/x86_64/modloop-lts"
        mv -f "$x86/boot/vmlinuz-lts" "$out/guest/x86_64/Image"
        cp "$tmp/codeyard-init" "$tmp/codeyard-dhcp" "$x86/"
        cp "$out/cache/$x86_root" "$x86/alpine.tar.gz"
        (cd runtime/guest && CGO_ENABLED=0 GOOS=linux GOARCH=amd64 "$go_bin" build -mod=readonly -trimpath -ldflags="-s -w" -o "$x86/codeyard-agent" .)
        (cd "$x86" && "$archive_tool" --format=newc --uid 0 --gid 0 -cf overlay codeyard-init codeyard-dhcp codeyard-agent alpine.tar.gz)
        finish_initramfs "$x86" "$out/guest/x86_64/initramfs"
        tar -xOf "$x86/alpine.tar.gz" ./lib/apk/db/installed > "$out/guest/x86_64/alpine-package-manifest"
        cat >> "$out/guest/SOURCES" <<'EOF'
Dedicated amd64 workloads use the corresponding x86_64 Alpine 3.22.8
standard ISO and minirootfs from https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/.
The package manifest for that filesystem is in x86_64/alpine-package-manifest.
EOF
    fi
    emu=qemu-user-static_8.2.2+ds-0ubuntu1.18_arm64.deb
    fetch "$emu" 0565144632acc09b92da93e5ef9a2f44fa092797c5b0949744351b184ad948a8 "https://ports.ubuntu.com/ubuntu-ports/pool/universe/q/qemu/$emu"
    "$archive_tool" -xOf "$out/cache/$emu" data.tar.zst | "$archive_tool" -xf - -C "$tmp" ./usr/bin/qemu-x86_64-static ./usr/share/doc/qemu-user-static/copyright
    cp "$tmp/usr/share/doc/qemu-user-static/copyright" "$out/guest/qemu-user-copyright"
    fetch qemu-COPYING-v8.2.2 6f04ae8364d0079a192b14635f4b1da294ce18724c034c39a6a41d1b09df6100 https://raw.githubusercontent.com/qemu/qemu/v8.2.2/COPYING
    cp "$out/cache/qemu-COPYING-v8.2.2" "$out/guest/"
    (cd "$tmp/usr/bin" && "$archive_tool" --format=newc --uid 0 --gid 0 -cf "$out/guest/amd64-initramfs" qemu-x86_64-static)
    cat >>"$out/guest/SOURCES" <<'EOF'
Linux guests use Ubuntu's arm64 qemu-x86_64-static from qemu-user-static
8.2.2+ds-0ubuntu1.18. Its notices accompany this file in qemu-user-copyright
and qemu-COPYING-v8.2.2. The corresponding source and packaging are at
https://launchpad.net/ubuntu/+source/qemu/1:8.2.2+ds-0ubuntu1.18
EOF
    install -m 755 runtime/linux/codeyard-runtime "$out/codeyard-runtime"
    install -m 755 runtime/linux/codeyard-runtime-menu "$out/codeyard-runtime-menu"
    exit 0
fi
xcrun swiftc -O -target arm64-apple-macos11 -framework Virtualization runtime/macos/*.swift -o "$out/codeyard-runtime"
codesign --force --sign - --entitlements runtime/macos/virtualization.entitlements "$out/codeyard-runtime"
