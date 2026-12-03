#!/usr/bin/env bash
# Boot the packaged arm64 guest under QEMU on a Linux host.
set -euo pipefail
guest=$(realpath "${1:?usage: test-linux-runtime-guest.sh GUEST_RESOURCE_DIRECTORY}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/overlay"
cd "$tmp/overlay"
echo "set -- alpine /bin/echo linux-qemu-workload-ok" >codeyard-args
echo '[]' >codeyard-env.json
echo '{}' >image-config.json
touch codeyard-offline codeyard-setup
cp "$guest/initramfs" "$tmp/initrd"
find . -type f -printf '%P\n' | cpio --quiet -o -H newc >>"$tmp/initrd"
cd "$tmp"
timeout 90 qemu-system-aarch64 -machine virt,accel=tcg -cpu cortex-a72 -m 384 -smp 1 \
    -nodefaults -display none -no-reboot -serial file:kernel.log \
    -kernel "$guest/Image" -initrd initrd -append 'console=ttyAMA0 rdinit=/codeyard-init panic=-1' \
    -device virtio-serial-pci \
    -chardev file,id=out,path=output -device virtconsole,chardev=out \
    -chardev file,id=exit,path=status -device virtconsole,chardev=exit \
    -chardev file,id=err,path=stderr -device virtconsole,chardev=err \
    -chardev null,id=control -device virtconsole,chardev=control
if [[ $(tr -d '\r\n' <status) != 0 || $(tr -d '\r\n' <output) != linux-qemu-workload-ok ]]; then
    tail -n 20 kernel.log stderr >&2
    exit 1
fi
echo "Linux QEMU guest workload and exit status verified"
