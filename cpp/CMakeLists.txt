cmake_minimum_required(VERSION 3.20)
# C is enabled because LLVMConfig probes C headers (libedit).
project(lcm_engine LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_CXX_VISIBILITY_PRESET hidden)
set(CMAKE_VISIBILITY_INLINES_HIDDEN ON)
# Keep the LLVM library directory in the installed rpath.
set(CMAKE_INSTALL_RPATH_USE_LINK_PATH ON)

# ADR-012: LLVM/Clang 18.1.8 is located through CMAKE_PREFIX_PATH.
find_package(Clang 18.1.8 EXACT CONFIG REQUIRED)

add_library(lcm_engine SHARED
  src/ffi/lcm_engine.cpp
  src/build_profile/build_profile.cpp
  src/preprocessor/profile_trace.cpp
  src/preprocessor/profile_location.cpp
  src/effective_ast/evidence.cpp
  src/source_index/source_index.cpp
  src/source_index/directives.cpp
  src/source_index/function_boundaries.cpp
  src/source_index/source_complexity.cpp)
target_include_directories(lcm_engine
  PUBLIC include
  PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
target_compile_definitions(lcm_engine PRIVATE LCM_ENGINE_BUILDING ${LLVM_DEFINITIONS})
if(NOT LLVM_ENABLE_RTTI)
  target_compile_options(lcm_engine PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
endif()
# The LLVM/Clang libraries are linked statically so the engine has no runtime
# dependency on the LLVM installation.
target_link_libraries(lcm_engine PRIVATE clangFrontend clangParse clangSema clangAST clangLex clangBasic LLVMSupport)

install(TARGETS lcm_engine
  RUNTIME DESTINATION bin
  LIBRARY DESTINATION lib
  ARCHIVE DESTINATION lib)
install(FILES include/lcm/lcm_engine.h DESTINATION include/lcm)

option(LCM_BUILD_SOURCE_TESTS "Build native source-index contract tests" OFF)
if(LCM_BUILD_SOURCE_TESTS)
  enable_testing()
  # The native tests exercise internal source-index entry points without
  # exporting them from the shared library or changing the C ABI.
  add_executable(lcm_source_complexity_test
    ../tests/cpp/source_complexity_test.cpp
    src/source_index/source_index.cpp
    src/source_index/directives.cpp
    src/source_index/function_boundaries.cpp
    src/source_index/source_complexity.cpp)
  target_include_directories(lcm_source_complexity_test
    PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
  target_compile_definitions(lcm_source_complexity_test PRIVATE ${LLVM_DEFINITIONS})
  if(NOT LLVM_ENABLE_RTTI)
    target_compile_options(lcm_source_complexity_test PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
  endif()
  target_link_libraries(lcm_source_complexity_test PRIVATE clangLex clangBasic LLVMSupport)
  add_test(NAME source_complexity
    COMMAND lcm_source_complexity_test "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c")
endif()
