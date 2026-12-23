# Explicit opt-in for a local Windows Turbo Vulkan build. Keep the normal
# CPU and GPU portability settings, including the pinned upstream checks.
set(SOTTO_TURBO_VK PACKED)
include("${CMAKE_CURRENT_LIST_DIR}/ggml-baseline.cmake")
