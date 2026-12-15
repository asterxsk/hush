cmake_minimum_required(VERSION 3.16)
project(hush_cleanup LANGUAGES C CXX)

set(CMAKE_C_STANDARD 11)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

if(NOT DEFINED LLAMA_SRC_DIR)
    message(FATAL_ERROR "LLAMA_SRC_DIR must be set to the llama.cpp source directory")
endif()

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_COMMON OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TOOLS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_SERVER OFF CACHE BOOL "" FORCE)
set(LLAMA_CURL OFF CACHE BOOL "" FORCE)
set(LLAMA_HTTPLIB OFF CACHE BOOL "" FORCE)
set(GGML_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(GGML_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_VULKAN OFF CACHE BOOL "" FORCE)
set(GGML_CUDA OFF CACHE BOOL "" FORCE)
set(GGML_METAL OFF CACHE BOOL "" FORCE)
set(GGML_BLAS OFF CACHE BOOL "" FORCE)
set(GGML_ACCELERATE OFF CACHE BOOL "" FORCE)
set(GGML_RPC OFF CACHE BOOL "" FORCE)
set(GGML_CCACHE OFF CACHE BOOL "" FORCE)
set(GGML_LLAMAFILE OFF CACHE BOOL "" FORCE)
set(GGML_BACKEND_DL OFF CACHE BOOL "" FORCE)
set(GGML_CPU_ALL_VARIANTS OFF CACHE BOOL "" FORCE)

if(NOT MSVC)
    add_compile_options(-Os -ffunction-sections -fdata-sections -fvisibility=hidden)
endif()

# MinGW-w64 GCC on Win64 emits 32-byte aligned vmovaps/vmovdqa instructions for AVX/AVX2
# stack spills even though Win64 SEH only guarantees 16-byte stack alignment, causing
# 0xc0000005 access violations during ggml CPU inference. Force GNU as to emit unaligned
# vector moves so AVX/AVX2 stay fast and crash-free on Windows.
if(MINGW AND (CMAKE_C_COMPILER_ID STREQUAL "GNU" OR CMAKE_CXX_COMPILER_ID STREQUAL "GNU"))
    add_compile_options(-Wa,-muse-unaligned-vector-move)
endif()

add_subdirectory("${LLAMA_SRC_DIR}" "${CMAKE_BINARY_DIR}/llama" EXCLUDE_FROM_ALL)

set(HUSH_CLEANUP_COMMON_FLAGS "")
if(NOT MSVC)
    list(APPEND HUSH_CLEANUP_COMMON_FLAGS -Os -ffunction-sections -fdata-sections -fvisibility=hidden)
endif()

if(ANDROID)
    add_library(hush_cleanup_jni SHARED
        cleanup_core.cpp
        jni_android.cpp
    )
    target_link_libraries(hush_cleanup_jni PRIVATE llama ggml log)
    target_compile_options(hush_cleanup_jni PRIVATE ${HUSH_CLEANUP_COMMON_FLAGS})
    target_link_options(hush_cleanup_jni PRIVATE
        -Wl,--gc-sections
        -Wl,--exclude-libs,ALL
        -Wl,-z,max-page-size=16384
        -Wl,-s
    )
else()
    add_executable(hush-cleanup
        cleanup_core.cpp
        main_desktop.cpp
    )
    target_link_libraries(hush-cleanup PRIVATE llama ggml)
    target_compile_options(hush-cleanup PRIVATE ${HUSH_CLEANUP_COMMON_FLAGS})
    if(APPLE)
        target_link_options(hush-cleanup PRIVATE -Wl,-dead_strip)
    elseif(NOT MSVC)
        target_link_options(hush-cleanup PRIVATE -Wl,--gc-sections -Wl,-s)
        if(MINGW)
            target_link_options(hush-cleanup PRIVATE -static -static-libgcc -static-libstdc++)
        endif()
    endif()
endif()
