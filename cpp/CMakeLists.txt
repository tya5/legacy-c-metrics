cmake_minimum_required(VERSION 3.20)
# C is enabled because LLVMConfig probes C headers (libedit).
project(lcm_engine LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

# ADR-012: LLVM/Clang 18.1.8 is located through CMAKE_PREFIX_PATH.
find_package(Clang 18.1.8 EXACT CONFIG REQUIRED)

set(LCM_SOURCE_INDEX_SOURCES
  src/source_index/source_index.cpp
  src/source_index/directives.cpp
  src/source_index/fingerprints.cpp
  src/source_index/function_boundaries.cpp
  src/source_index/halstead.cpp
  src/source_index/identifiers.cpp
  src/source_index/records.cpp
  src/source_index/pair_tokens.cpp
  src/source_index/source_complexity.cpp)
set(LCM_FUNCTION_CORRESPONDENCE_SOURCE src/function_correspondence/correspondence.cpp)

# Compile options of every target built with LLVM's headers.
function(lcm_llvm_target target)
  target_include_directories(${target} PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
  target_compile_definitions(${target} PRIVATE ${LLVM_DEFINITIONS})
  if(NOT LLVM_ENABLE_RTTI)
    target_compile_options(${target} PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
  endif()
  # Clang's generated driver option tables need MSVC's conforming
  # preprocessor, as in LLVM's own MSVC build.
  target_compile_options(${target} PRIVATE $<$<CXX_COMPILER_ID:MSVC>:/Zc:preprocessor>)
endfunction()

# ADR-016/ADR-037: Clang's own builtin headers are part of every profile's
# search path. Those of the LLVM/Clang used for the build are embedded in the
# engine (src/profile/builtin_headers.cpp shows them to Clang).
set(LCM_BUILTIN_HEADERS_DIR "${LLVM_LIBRARY_DIR}/clang/${LLVM_VERSION_MAJOR}/include")
if(NOT EXISTS "${LCM_BUILTIN_HEADERS_DIR}/stddef.h")
  message(FATAL_ERROR "Clang builtin headers not found in ${LCM_BUILTIN_HEADERS_DIR}")
endif()
add_executable(lcm_embed_headers tools/embed_headers.cpp)
lcm_llvm_target(lcm_embed_headers)
target_link_libraries(lcm_embed_headers PRIVATE LLVMSupport)
file(GLOB_RECURSE LCM_BUILTIN_HEADER_FILES CONFIGURE_DEPENDS "${LCM_BUILTIN_HEADERS_DIR}/*")
# Without dangling links (conda-forge's `omp.h`), which the tool skips too.
set(LCM_BUILTIN_HEADER_INPUTS)
foreach(file IN LISTS LCM_BUILTIN_HEADER_FILES)
  if(EXISTS "${file}")
    list(APPEND LCM_BUILTIN_HEADER_INPUTS "${file}")
  endif()
endforeach()
set(LCM_EMBEDDED_HEADERS "${CMAKE_CURRENT_BINARY_DIR}/embedded_headers.cpp")
add_custom_command(OUTPUT "${LCM_EMBEDDED_HEADERS}"
  COMMAND lcm_embed_headers "${LCM_BUILTIN_HEADERS_DIR}" "${LCM_EMBEDDED_HEADERS}"
  DEPENDS lcm_embed_headers ${LCM_BUILTIN_HEADER_INPUTS}
  VERBATIM)

add_library(lcm_engine STATIC
  src/ffi/lcm_engine.cpp
  src/profile/builtin_headers.cpp
  "${LCM_EMBEDDED_HEADERS}"
  src/profile/compile_invocation.cpp
  src/profile/compiled_text.cpp
  src/profile/include_guard.cpp
  src/profile/profile_analysis.cpp
  src/profile/read_record.cpp
  src/effective_ast/evidence.cpp
  src/effective_ast/records.cpp
  src/effective_ast/cognitive.cpp
  src/effective_ast/statements.cpp
  src/effective_ast/exits.cpp
  src/effective_ast/declarations.cpp
  src/effective_ast/evaluation.cpp
  src/effective_ast/complexity.cpp
  src/effective_ast/interrupts.cpp
  ${LCM_SOURCE_INDEX_SOURCES}
  ${LCM_FUNCTION_CORRESPONDENCE_SOURCE}
  src/function_correspondence/profile_evidence.cpp)
target_include_directories(lcm_engine PUBLIC include)
lcm_llvm_target(lcm_engine)
# Target infos only (no MC or code generation): the driver checks a
# compiler-name target prefix against the registered targets.
set(LCM_TARGET_INFO_LIBS)
foreach(target IN LISTS LLVM_TARGETS_TO_BUILD)
  list(APPEND LCM_TARGET_INFO_LIBS LLVM${target}Info)
endforeach()
target_link_libraries(lcm_engine PRIVATE clangFrontend clangDriver clangParse clangSema clangAnalysis clangAST clangLex clangBasic ${LCM_TARGET_INFO_LIBS} LLVMSupport)

# ADR-037: `lcm` links the static engine itself. The link line for
# lcm-cpp-bridge's build script: the engine, then every library it needs, each
# before the libraries it uses (CMake's own resolution of the imported LLVM and
# Clang targets), then the C++ runtime a C linker does not add.
function(lcm_link_items item)
  # Items selected by link language are resolved for `lcm`, which links as
  # C++; file(GENERATE) cannot evaluate them.
  while(item MATCHES "\\$<LINK_LANGUAGE:([^>]*)>")
    set(expression "${CMAKE_MATCH_0}")
    string(REPLACE "," ";" languages "${CMAKE_MATCH_1}")
    if("CXX" IN_LIST languages)
      string(REPLACE "${expression}" "1" item "${item}")
    else()
      string(REPLACE "${expression}" "0" item "${item}")
    endif()
  endwhile()
  while(item MATCHES "^\\$<(LINK_ONLY|0|1):(.*)>$")
    if(CMAKE_MATCH_1 STREQUAL "0")
      return()
    endif()
    set(item "${CMAKE_MATCH_2}")
  endwhile()
  get_property(seen GLOBAL PROPERTY LCM_LINK_SEEN)
  if(item IN_LIST seen)
    return()
  endif()
  set_property(GLOBAL APPEND PROPERTY LCM_LINK_SEEN "${item}")
  if(NOT TARGET "${item}")
    set_property(GLOBAL APPEND PROPERTY LCM_LINK_USED_FIRST "${item}")
    return()
  endif()
  get_target_property(imported "${item}" IMPORTED)
  if(imported)
    get_target_property(uses "${item}" INTERFACE_LINK_LIBRARIES)
  else()
    get_target_property(uses "${item}" LINK_LIBRARIES)
  endif()
  if(NOT uses)
    set(uses "")
  endif()
  # A generator expression can span several list elements (LLVMSupport's
  # MSVC `$<$<NOT:$<LINK_LANGUAGE:Swift>>:delayimp;-delayload:...>`): it stays
  # one item, its elements joined by the line breaks of the link line.
  set(pending "")
  foreach(use IN LISTS uses)
    if(pending STREQUAL "")
      set(pending "${use}")
    else()
      string(APPEND pending "\n${use}")
    endif()
    string(REGEX MATCHALL "\\$<" opened "${pending}")
    string(REGEX MATCHALL ">" closed "${pending}")
    list(LENGTH opened opened)
    list(LENGTH closed closed)
    if(opened EQUAL closed)
      lcm_link_items("${pending}")
      set(pending "")
    endif()
  endforeach()
  if(NOT pending STREQUAL "")
    message(FATAL_ERROR "Unbalanced generator expression in the link items of ${item}: ${pending}")
  endif()
  get_target_property(type "${item}" TYPE)
  if(NOT type STREQUAL "INTERFACE_LIBRARY")
    set_property(GLOBAL APPEND PROPERTY LCM_LINK_USED_FIRST "$<TARGET_LINKER_FILE:${item}>")
  endif()
endfunction()
lcm_link_items(lcm_engine)
get_property(LCM_LINK_LINE GLOBAL PROPERTY LCM_LINK_USED_FIRST)
list(REVERSE LCM_LINK_LINE)
set(LCM_CXX_RUNTIME ${CMAKE_CXX_IMPLICIT_LINK_LIBRARIES})
list(REMOVE_ITEM LCM_CXX_RUNTIME ${CMAKE_C_IMPLICIT_LINK_LIBRARIES})
# ADR-037: on Linux, libstdc++ is linked statically. A shared libLLVM (the
# development and CI LLVM) needs the shared libstdc++, which the engine then
# uses too.
if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND NOT LLVM_LINK_LLVM_DYLIB)
  execute_process(COMMAND "${CMAKE_CXX_COMPILER}" -print-file-name=libstdc++.a
    OUTPUT_VARIABLE LCM_STATIC_LIBSTDCXX OUTPUT_STRIP_TRAILING_WHITESPACE
    COMMAND_ERROR_IS_FATAL ANY)
  if(NOT IS_ABSOLUTE "${LCM_STATIC_LIBSTDCXX}")
    message(FATAL_ERROR "${CMAKE_CXX_COMPILER} has no libstdc++.a")
  endif()
  list(TRANSFORM LCM_CXX_RUNTIME REPLACE "^stdc\\+\\+$" "${LCM_STATIC_LIBSTDCXX}")
endif()
list(APPEND LCM_LINK_LINE ${LCM_CXX_RUNTIME})
list(JOIN LCM_LINK_LINE "\n" LCM_LINK_LINE)
file(GENERATE OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/lcm_engine_link.txt"
  CONTENT "${LCM_LINK_LINE}\n")
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/lcm_engine_link.txt" DESTINATION .)

# Native contract tests (testing.md §5, C++ unit layer); CI runs them on every
# host with ctest.
option(LCM_BUILD_NATIVE_TESTS "Build the native contract tests" OFF)
if(LCM_BUILD_NATIVE_TESTS)
  enable_testing()
  # The native tests exercise internal source-index entry points without
  # changing the C ABI.
  function(lcm_source_test target source)
    add_executable(${target} ${source} ${LCM_SOURCE_INDEX_SOURCES} ${ARGN})
    lcm_llvm_target(${target})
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
  target_link_libraries(lcm_ast_function_correspondence_test PRIVATE clangFrontend clangDriver clangParse clangSema clangAnalysis clangAST ${LCM_TARGET_INFO_LIBS})
  add_test(NAME ast_function_correspondence
    COMMAND lcm_ast_function_correspondence_test "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/correspondence")
  add_executable(lcm_effective_evaluation_test
    ../tests/cpp/effective_evaluation_test.cpp
    src/effective_ast/evaluation.cpp)
  lcm_llvm_target(lcm_effective_evaluation_test)
  target_link_libraries(lcm_effective_evaluation_test PRIVATE clangTooling)
  add_test(NAME effective_evaluation COMMAND lcm_effective_evaluation_test)
endif()
