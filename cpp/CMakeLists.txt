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
  src/source_index/source_complexity.cpp)
set(LCM_FUNCTION_CORRESPONDENCE_SOURCE src/function_correspondence/correspondence.cpp)

add_library(lcm_engine SHARED
  src/ffi/lcm_engine.cpp
  src/ffi/profile_replay_wire.cpp
  src/build_profile/build_profile.cpp
  src/preprocessor/profile_trace.cpp
  src/preprocessor/conditional_evidence.cpp
  src/preprocessor/profile_location.cpp
  src/preprocessor/replay_evidence.cpp
  src/preprocessor/replay_qualification.cpp
  src/effective_ast/evidence.cpp
  src/effective_ast/evaluation.cpp
  src/effective_ast/complexity.cpp
  ${LCM_SOURCE_INDEX_SOURCES}
  ${LCM_FUNCTION_CORRESPONDENCE_SOURCE}
  src/function_correspondence/complexity.cpp
  src/function_correspondence/profile_evidence.cpp)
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
  function(lcm_source_test target source)
    add_executable(${target} ${source} ${LCM_SOURCE_INDEX_SOURCES} ${ARGN})
    target_include_directories(${target}
      PRIVATE src ${LLVM_INCLUDE_DIRS} ${CLANG_INCLUDE_DIRS})
    target_compile_definitions(${target} PRIVATE ${LLVM_DEFINITIONS})
    if(NOT LLVM_ENABLE_RTTI)
      target_compile_options(${target} PRIVATE $<IF:$<CXX_COMPILER_ID:MSVC>,/GR-,-fno-rtti>)
    endif()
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
  list(REMOVE_ITEM LCM_PROFILE_TEST_SOURCES src/ffi/lcm_engine.cpp src/ffi/profile_replay_wire.cpp ${LCM_SOURCE_INDEX_SOURCES})
  lcm_source_test(lcm_ast_function_correspondence_test ../tests/cpp/ast_function_correspondence_test.cpp
    ${LCM_PROFILE_TEST_SOURCES})
  target_link_libraries(lcm_ast_function_correspondence_test PRIVATE clangFrontend clangParse clangSema clangAST)
  add_test(NAME ast_function_correspondence
    COMMAND lcm_ast_function_correspondence_test "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/correspondence")
  lcm_source_test(lcm_internal_effective_complexity_test ../tests/cpp/internal_effective_complexity_test.cpp
    ${LCM_PROFILE_TEST_SOURCES})
  target_link_libraries(lcm_internal_effective_complexity_test PRIVATE clangFrontend clangParse clangSema clangAST)
  add_test(NAME internal_effective_complexity
    COMMAND lcm_internal_effective_complexity_test
      "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/correspondence"
      "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/active-macro")
  lcm_source_test(lcm_closed_profile_replay_test ../tests/cpp/closed_profile_replay_test.cpp
    ${LCM_PROFILE_TEST_SOURCES})
  target_link_libraries(lcm_closed_profile_replay_test PRIVATE clangFrontend clangParse clangSema clangAST)
  add_test(NAME closed_profile_replay COMMAND lcm_closed_profile_replay_test
    "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/combined"
    "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/pragma"
    "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/next"
    "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/c/profile/source-location")
endif()

option(LCM_BUILD_EFFECTIVE_AST_TESTS "Build native AST evaluation contract tests" OFF)
if(LCM_BUILD_EFFECTIVE_AST_TESTS)
  enable_testing()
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
