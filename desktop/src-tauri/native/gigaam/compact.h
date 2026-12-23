#pragma once

#include <cstdint>
#include <cstring>
#include <filesystem>
#include <stdexcept>
#include <string>
#include <utility>
#include <unordered_map>
#include "onnxruntime_cxx_api.h"

namespace sotto {

// The catalog's large ONNX raw_data fields use tag 0x4a and lengths
// divisible by 128. A candidate is only a hint: compare every byte before
// referencing it. Unknown or transformed tensors stay inline.
class WeightIndex {
 public:
  WeightIndex(const uint8_t *data, size_t size, const char *filename)
      : data_(data), filename_(std::filesystem::u8path(filename)) {
    for (size_t pos = 0; pos + 3 < size;) {
      auto hit = static_cast<const uint8_t *>(
          std::memchr(data + pos, 0x4a, size - pos - 3));
      if (!hit) break;
      pos = static_cast<size_t>(hit - data) + 1;
      if (data[pos] != 0x80) continue;
      size_t length = 0;
      for (size_t j = 1; j <= 4 && pos + j < size; ++j) {
        const auto byte = data[pos + j];
        length |= size_t(byte & 127) << (7 * j);
        if (byte & 128) continue;
        const size_t offset = pos + j + 1;
        if (length >= 1024 && length <= size - offset) {
          ranges_.emplace(Prefix(data + offset), Range{offset, length});
        }
        break;
      }
    }
  }

  static OrtStatus *ORT_API_CALL Locate(
      void *state, const char *, const OrtValue *value,
      const OrtExternalInitializerInfo *input,
      OrtExternalInitializerInfo **location) noexcept {
    *location = nullptr;
    try {
      if (input) throw std::runtime_error("Expected inline weights");
      const auto &index = *static_cast<const WeightIndex *>(state);
      Ort::ConstValue tensor{value};
      const auto size = tensor.GetTensorSizeInBytes();
      if (size < 1024) return nullptr;
      const void *bytes = tensor.GetTensorRawData();
      if (!bytes) return nullptr;
      auto [it, end] = index.ranges_.equal_range(Prefix(bytes));
      for (; it != end; ++it) {
        const auto range = it->second;
        if (range.size == size &&
            std::memcmp(index.data_ + range.offset, bytes, size) == 0) {
          *location = Ort::ExternalInitializerInfo(
              index.filename_.c_str(), range.offset, size).release();
          break;
        }
      }
      return nullptr;
    } catch (...) {
      return Ort::GetApi().CreateStatus(ORT_FAIL, "Cannot link model weights");
    }
  }

 private:
  static uint64_t Prefix(const void *p) {
    uint64_t key;
    std::memcpy(&key, p, sizeof(key));
    return key;
  }
  struct Range { size_t offset, size; };
  const uint8_t *data_;
  std::filesystem::path filename_;
  std::unordered_multimap<uint64_t, Range> ranges_;
};

}  // namespace sotto
