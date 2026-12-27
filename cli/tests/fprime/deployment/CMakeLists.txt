cmake_minimum_required(VERSION 3.24.2)
find_package(Zephyr REQUIRED HINTS $ENV{ZEPHYR_BASE})
project(essiun-fprime C CXX)

# __FILE__ in assertions must be independent of checkout and staging paths.
# GCC uses the last matching map first (fprime also prefixes fprime-zephyr).
add_compile_options(
    "-fmacro-prefix-map=${CMAKE_CURRENT_LIST_DIR}=demo"
    "-fmacro-prefix-map=${FPRIME_FRAMEWORK_PATH}=fp"
    "-fmacro-prefix-map=${FPRIME_LIBRARY_LOCATIONS}=fpz"
    "-fmacro-prefix-map=${CMAKE_BINARY_DIR}=build"
)
include("${FPRIME_FRAMEWORK_PATH}/cmake/FPrime.cmake")
fprime_setup_included_code()
add_fprime_subdirectory("${CMAKE_CURRENT_LIST_DIR}/config")
add_fprime_subdirectory("${CMAKE_CURRENT_LIST_DIR}/Top")

# The default handler selects Linux sources. CdhCore uses Zephyr.FatalHandler.
set_target_properties(Svc_FatalHandler PROPERTIES EXCLUDE_FROM_ALL TRUE)
target_include_directories(fprime-zephyr_Drv_ZephyrUartDriver BEFORE PRIVATE
    "${CMAKE_CURRENT_LIST_DIR}/compat"
)

register_fprime_zephyr_deployment(Demo
    SOURCES "${CMAKE_CURRENT_LIST_DIR}/Main.cpp"
    DEPENDS Top
)
