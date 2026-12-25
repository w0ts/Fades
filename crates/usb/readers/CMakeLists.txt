cmake_minimum_required(VERSION 3.16)
project(engine_read CXX)
set(CMAKE_CXX_STANDARD 20)
include(FetchContent)
# libdjinterop, at the version the check was written with.
FetchContent_Declare(
  djinterop
  URL https://github.com/xsco/libdjinterop/archive/d61727c5a3369f79d11b70afba6c925ddeb7f54c.tar.gz)
FetchContent_MakeAvailable(djinterop)
add_executable(engine_read engine_read.cpp)
target_link_libraries(engine_read PRIVATE DjInterop)
target_include_directories(
  engine_read PRIVATE ${djinterop_SOURCE_DIR}/include ${djinterop_BINARY_DIR}/include)
