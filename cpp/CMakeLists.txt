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

set(LCM_SOURCE_INDEX_SOURCES
  src/source_index/source_index.cpp
  src/source_index/directives.cpp
  src/source_index/function_boundaries.cpp
  src/source_index/pair_tokens.cpp
  src/source_index/source_complexity.cpp)
set(LCM_FUNCTION_CORRESPONDENCE_SOURCE src/function_correspondence/correspondence.cpp)

# ADR-016: Clang's own builtin headers are part of every profile's search
# path. They belong to the LLVM/Clang used for the build.
set(LCM_CLANG_RESOURCE_DIR "${LLVM_LIBRARY_DIR}/clang/${LLVM_VERSION_MAJOR}")
if(NOT EXISTS "${LCM_CLANG_RESOURCE_DIR}/include/stddef.h")
  message(FATAL_ERROR "Clang resource headers not found in ${LCM_CLANG_RESOURCE_DIR}")
endif()

add_library(lcm_engine SHARED
  src/ffi/lcm_engine.cpp
  src/profile/compile_invocation.cpp
  src/profile/profile_analysis.cpp
  src/effective_ast/evidence.cpp
  src/effective_ast/statements.cpp
  src/effective_ast/evaluation.cpp
  src/effective_ast/complexity.cpp
  ${LCM_SOURCE_INDEX_SOURCES}
  ${LCM_FUNCTION_CORRESPONDENCE_SOURCE}
  src/function_correspondence/profile_evidence.cpp)
target_include_directories(lcm_engine
  PUBLIC include
  PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
target_compile_definitions(lcm_engine PRIVATE LCM_ENGINE_BUILDING ${LLVM_DEFINITIONS}
  LCM_CLANG_RESOURCE_DIR="${LCM_CLANG_RESOURCE_DIR}")
if(NOT LLVM_ENABLE_RTTI)
  target_compile_options(lcm_engine PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
endif()
# Clang's generated driver option tables need MSVC's conforming preprocessor,
# as in LLVM's own MSVC build.
target_compile_options(lcm_engine PRIVATE $<$<CXX_COMPILER_ID:MSVC>:/Zc:preprocessor>)
# The LLVM/Clang libraries are linked statically so the engine has no runtime
# dependency on the LLVM installation.
# Target infos only (no MC or code generation): the driver checks a
# compiler-name target prefix against the registered targets.
set(LCM_TARGET_INFO_LIBS)
foreach(target IN LISTS LLVM_TARGETS_TO_BUILD)
  list(APPEND LCM_TARGET_INFO_LIBS LLVM${target}Info)
endforeach()
target_link_libraries(lcm_engine PRIVATE clangFrontend clangDriver clangParse clangSema clangAST clangLex clangBasic ${LCM_TARGET_INFO_LIBS} LLVMSupport)

install(TARGETS lcm_engine
  RUNTIME DESTINATION bin
  LIBRARY DESTINATION lib
  ARCHIVE DESTINATION lib)
install(FILES include/lcm/lcm_engine.h DESTINATION include/lcm)

# Native contract tests (testing.md §5, C++ unit layer); CI runs them on every
# host with ctest.
option(LCM_BUILD_NATIVE_TESTS "Build the native contract tests" OFF)
if(LCM_BUILD_NATIVE_TESTS)
  enable_testing()
  # The native tests exercise internal source-index entry points without
  # exporting them from the shared library or changing the C ABI.
  function(lcm_source_test target source)
    add_executable(${target} ${source} ${LCM_SOURCE_INDEX_SOURCES} ${ARGN})
    target_include_directories(${target}
      PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
    target_compile_definitions(${target} PRIVATE ${LLVM_DEFINITIONS})
    if(NOT LLVM_ENABLE_RTTI)
      target_compile_options(${target} PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
    endif()
    target_compile_options(${target} PRIVATE $<$<CXX_COMPILER_ID:MSVC>:/Zc:preprocessor>)
    target_link_libraries(${target} PRIVATE clangLex clangBasic LLVMSupport)
  endfunction()

  lcm_source_test(lcm_source_complexity_test ../tests/cpp/source_complexity_test.cpp)
  lcm_source_test(lcm_function_correspondence_test ../tests/cpp/function_correspondence_test.cpp
    ${LCM_FUNCTION_CORRESPONDENCE_SOURCE})
  add_test(NAME source_complexity
    COMMAND lcm_source_complexity_test "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c")
  add_test(NAME function_correspondence COMMAND lcm_function_correspondence_test)
  # Reuse the frontend's own sources, including independent AST evaluation
  # additions, without exporting its internal functions or linking the FFI.
  get_target_property(LCM_PROFILE_TEST_SOURCES lcm_engine SOURCES)
  list(REMOVE_ITEM LCM_PROFILE_TEST_SOURCES src/ffi/lcm_engine.cpp ${LCM_SOURCE_INDEX_SOURCES})
  lcm_source_test(lcm_ast_function_correspondence_test ../tests/cpp/ast_function_correspondence_test.cpp
    ${LCM_PROFILE_TEST_SOURCES})
  target_compile_definitions(lcm_ast_function_correspondence_test PRIVATE
    LCM_CLANG_RESOURCE_DIR="${LCM_CLANG_RESOURCE_DIR}")
  target_link_libraries(lcm_ast_function_correspondence_test PRIVATE clangFrontend clangDriver clangParse clangSema clangAST ${LCM_TARGET_INFO_LIBS})
  add_test(NAME ast_function_correspondence
    COMMAND lcm_ast_function_correspondence_test "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/correspondence")
  add_executable(lcm_effective_evaluation_test
    ../tests/cpp/effective_evaluation_test.cpp
    src/effective_ast/evaluation.cpp)
  target_include_directories(lcm_effective_evaluation_test
    PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
  target_compile_definitions(lcm_effective_evaluation_test PRIVATE ${LLVM_DEFINITIONS})
  if(NOT LLVM_ENABLE_RTTI)
    target_compile_options(lcm_effective_evaluation_test PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
  endif()
  target_link_libraries(lcm_effective_evaluation_test PRIVATE clangTooling)
  add_test(NAME effective_evaluation COMMAND lcm_effective_evaluation_test)
endif()
