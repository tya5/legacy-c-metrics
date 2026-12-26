#!/usr/bin/env bash
# Build the LLVM/Clang 18.1.8 of the release `lcm` (ADR-037): the unmodified
# llvm.org source, static libraries only, without the optional dependencies the
# analysis does not use (zlib, zstd, libxml2, terminfo, libedit, libpfm), and
# installed with only what `cpp/CMakeLists.txt` uses: the engine's libraries
# with every library they need, the headers, Clang's builtin headers and the
# CMake packages. conda-forge's LLVM cannot be linked this way: it is built
# with zlib, zstd and libxml2 on every host, as the shared libLLVM on Linux and
# macOS, and with the DLL C runtime (/MD) on Windows.
#
# usage: tests/ci/build-release-llvm.sh WORK_DIR INSTALL_PREFIX
# On Windows, run it in an MSVC developer environment (cl on PATH).
set -euo pipefail

version=18.1.8
sha256=0b58557a6d32ceee97c8d533a59b9212d87e0fc4d2833924eb6c611247db2f2a
work=$1
prefix=$2

# The libraries the engine links (cpp/CMakeLists.txt: clangFrontend,
# clangDriver, clangParse, clangSema, clangAST, clangLex, clangBasic, the
# target infos of every target, LLVMSupport) and every library they need, as
# LLVM 18.1.8's build declares them. A library missing here fails the
# configuration of this build (an exported library needs one that is not
# exported) or of the engine (an unknown target).
libraries=(
  clangAPINotes clangAST clangASTMatchers clangAnalysis clangBasic clangDriver
  clangEdit clangFrontend clangLex clangParse clangSema clangSerialization
  clangSupport
  LLVMAggressiveInstCombine LLVMAnalysis LLVMAsmParser LLVMBinaryFormat
  LLVMBitReader LLVMBitstreamReader LLVMCore LLVMDebugInfoBTF
  LLVMDebugInfoCodeView LLVMDebugInfoDWARF LLVMDebugInfoMSF LLVMDebugInfoPDB
  LLVMDemangle LLVMFrontendHLSL LLVMFrontendOffloading LLVMFrontendOpenMP
  LLVMIRReader LLVMInstCombine LLVMMC LLVMMCParser LLVMObject LLVMOption
  LLVMProfileData LLVMRemarks LLVMScalarOpts LLVMSupport LLVMSymbolize
  LLVMTargetParser LLVMTextAPI LLVMTransformUtils LLVMWindowsDriver
  LLVMAArch64Info LLVMAMDGPUInfo LLVMARMInfo LLVMAVRInfo LLVMBPFInfo
  LLVMHexagonInfo LLVMLanaiInfo LLVMLoongArchInfo LLVMMSP430Info LLVMMipsInfo
  LLVMNVPTXInfo LLVMPowerPCInfo LLVMRISCVInfo LLVMSparcInfo LLVMSystemZInfo
  LLVMVEInfo LLVMWebAssemblyInfo LLVMX86Info LLVMXCoreInfo
)
components=("${libraries[@]}" llvm-headers clang-headers clang-resource-headers
  cmake-exports clang-cmake-exports)

mkdir -p "$work"
cd "$work"
archive=llvm-project-$version.src.tar.xz
curl -fsSL -o "$archive" \
  "https://github.com/llvm/llvm-project/releases/download/llvmorg-$version/$archive"
actual=$(cmake -E sha256sum "$archive" | cut -d' ' -f1)
if [ "$actual" != "$sha256" ]; then
  echo "$archive: sha256 $actual, expected $sha256" >&2
  exit 1
fi
# The test trees are not built (and hold symbolic links Windows cannot extract).
tar -xJf "$archive" --exclude='*/test' --exclude='*/unittests' \
  "llvm-project-$version.src/llvm" "llvm-project-$version.src/clang" \
  "llvm-project-$version.src/cmake" "llvm-project-$version.src/third-party"

options=()
if [ "${RUNNER_OS:-}" = "Windows" ]; then
  # ADR-037: the static C runtime (/MT), as `lcm` is linked with crt-static.
  options=(-DCMAKE_C_COMPILER=cl -DCMAKE_CXX_COMPILER=cl
    -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded)
fi
cmake -S "llvm-project-$version.src/llvm" -B build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$prefix" \
  -DLLVM_ENABLE_PROJECTS=clang \
  -DLLVM_ENABLE_ZLIB=OFF \
  -DLLVM_ENABLE_ZSTD=OFF \
  -DLLVM_ENABLE_LIBXML2=OFF \
  -DLLVM_ENABLE_TERMINFO=OFF \
  -DLLVM_ENABLE_LIBEDIT=OFF \
  -DLLVM_ENABLE_LIBPFM=OFF \
  -DLLVM_INCLUDE_TESTS=OFF \
  -DLLVM_INCLUDE_EXAMPLES=OFF \
  -DLLVM_INCLUDE_BENCHMARKS=OFF \
  -DLLVM_INCLUDE_DOCS=OFF \
  -DCLANG_INCLUDE_TESTS=OFF \
  -DCLANG_INCLUDE_DOCS=OFF \
  "-DLLVM_DISTRIBUTION_COMPONENTS=$(IFS=';'; echo "${components[*]}")" \
  ${options[@]+"${options[@]}"}
cmake --build build --target install-distribution
