#!/usr/bin/env bash
# Cross-compiles client and server for Windows into dist/windows.
set -euo pipefail
cd "$(dirname "$0")"
release/licenses.sh
./dev.sh env VOXDEN_LICENSES=/work/dist/third-party.txt cargo build --locked --release --target x86_64-pc-windows-gnu -p voxden -p voxden-server
mkdir -p dist/windows
./dev.sh sh -c 'cp --remove-destination /cache/target/x86_64-pc-windows-gnu/release/voxden.exe /cache/target/x86_64-pc-windows-gnu/release/voxden-server.exe dist/windows/'
# The programs must run on a fresh Windows: only DLLs that Windows itself ships.
extra=$(./dev.sh sh -c 'x86_64-w64-mingw32-objdump -p dist/windows/voxden.exe dist/windows/voxden-server.exe' | awk '/DLL Name:/ {print tolower($3)}' | sort -u \
  | grep -vE '^(api-ms-win-.*|kernel32|user32|gdi32|comdlg32|shell32|ole32|oleaut32|advapi32|ws2_32|ntdll|msvcrt|opengl32|imm32|dwmapi|uxtheme|crypt32|bcrypt|bcryptprimitives|userenv|secur32|propsys|shcore|combase|iphlpapi|version|winmm|uiautomationcore|setupapi|shlwapi)(\.dll)?$' || true)
[ -z "$extra" ] || { echo "Unexpected DLL dependencies: $extra" >&2; exit 1; }
ls -lh dist/windows
