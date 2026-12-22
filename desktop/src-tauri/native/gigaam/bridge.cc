#include <cstdint>
#include <cstdio>
#include <exception>
#include <filesystem>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "sherpa-onnx/csrc/offline-recognizer-gigaam-impl.h"
#include "sherpa-onnx/csrc/offline-recognizer-impl.h"
#include "onnxruntime_cxx_api.h"

#ifdef _WIN32
#define SOTTO_EXPORT __declspec(dllexport)
#else
#define SOTTO_EXPORT __attribute__((visibility("default")))
#endif

namespace {

struct Recognizer {
  std::unique_ptr<sherpa_onnx::OfflineRecognizerImpl> engine;
  std::string text;
};

void ReportError(char *buffer, size_t size, const char *message) noexcept {
  if (size != 0) std::snprintf(buffer, size, "%s", message);
}

#if defined(__APPLE__) && defined(__aarch64__)
// This library has a private ORT singleton. Either an export or a recognizer
// can create it first, so both entry points must provide the shared pool.
Ort::Env CreateRuntimeEnv(int32_t threads) {
  Ort::ThreadingOptions pools;
  pools.SetGlobalIntraOpNumThreads(threads);
  pools.SetGlobalInterOpNumThreads(1);
  pools.SetGlobalSpinControl(0);
  return Ort::Env(pools, ORT_LOGGING_LEVEL_ERROR, "sotto-gigaam");
}
#endif

struct MatrixLayout {
  ONNXTensorElementDataType type;
  size_t matrices;
  size_t inputs;
};

#if defined(__APPLE__) && defined(__aarch64__) && ORT_API_VERSION >= 23 && !defined(ORT_MINIMAL_BUILD)
#define SOTTO_GIGAAM_EDITOR 1
struct MatrixInputs {
  explicit MatrixInputs(ONNXTensorElementDataType type) : type(type) {}
  const ONNXTensorElementDataType type;
  std::mutex mutex;
  std::vector<Ort::ValueInfo> entries;
};

// Inspect the original initializers before optimization. Returning a null
// location keeps them in the model. The scan's serialized output is unused.
OrtStatus *ORT_API_CALL CollectMatrices(
    void *state, const char *name, const OrtValue *value,
    const OrtExternalInitializerInfo *, OrtExternalInitializerInfo **location) noexcept {
  *location = nullptr;
  try {
    Ort::ConstValue tensor{value};
    auto info = tensor.GetTensorTypeAndShapeInfo();
    auto &weights = *static_cast<MatrixInputs *>(state);
    if (info.GetElementType() == weights.type && info.GetDimensionsCount() == 2) {
      auto type = tensor.GetTypeInfo();
      std::lock_guard<std::mutex> lock(weights.mutex);
      weights.entries.emplace_back(name, type.GetConst());
    }
    return nullptr;
  } catch (...) {
    return Ort::GetApi().CreateStatus(ORT_FAIL, "Cannot inspect model weights");
  }
}

OrtStatus *ORT_API_CALL DiscardScan(void *, const void *, size_t) noexcept {
  return nullptr;
}

void PrepareMappedMatrices(const Ort::Env &env, const std::filesystem::path &input,
                           const Ort::SessionOptions &options, const MatrixLayout &layout) {
  MatrixInputs weights(layout.type);
  {
    Ort::SessionOptions base;
    base.SetIntraOpNumThreads(1);
    base.SetInterOpNumThreads(1);
    base.SetGraphOptimizationLevel(ORT_DISABLE_ALL);
    Ort::ModelCompilationOptions scan(env, base);
    scan.SetInputModelPath(input.c_str());
    scan.SetGraphOptimizationLevel(ORT_DISABLE_ALL);
    scan.SetFlags(OrtCompileApiFlags_NONE);
    scan.SetOutputModelGetInitializerLocationFunc(CollectMatrices, &weights);
    scan.SetOutputModelWriteFunc(DiscardScan, nullptr);
    Ort::ThrowOnError(Ort::CompileModel(env, scan));
  }

  auto session = Ort::Session::CreateModelEditorSession(env, input.c_str(), options);
  auto inputs = session.GetInputs();
  if (inputs.size() != layout.inputs || weights.entries.size() != layout.matrices) {
    throw std::runtime_error("Unexpected matrix layout");
  }
  // An input with a default initializer stays mapped instead of being packed.
  // Leave the convolutions constant to preserve the original numeric path.
  for (auto &weight : weights.entries) inputs.emplace_back(std::move(weight));
  Ort::Graph graph;
  graph.SetInputs(inputs);
  Ort::Model update(std::vector<Ort::Model::DomainOpsetPair>{{"", session.GetOpset("")}});
  update.AddGraph(graph);
  session.FinalizeModelEditorSession(update, options);
}
#endif

// Export only the heavy graph. Giving every session in a transducer the
// same output path would overwrite the encoder with the decoder or joiner.
int32_t ExportOrt(const char *input, const char *output, int32_t threads,
                  const MatrixLayout *layout) noexcept {
  try {
#if defined(__APPLE__) && defined(__aarch64__)
    auto env = CreateRuntimeEnv(threads);
#else
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR, "sotto-cache");
#endif
    Ort::SessionOptions options;
    options.SetIntraOpNumThreads(threads);
    options.SetInterOpNumThreads(threads);
    options.SetGraphOptimizationLevel(ORT_ENABLE_ALL);
    options.SetOptimizedModelFilePath(std::filesystem::u8path(output).c_str());
    if (layout) {
#ifdef SOTTO_GIGAAM_EDITOR
      PrepareMappedMatrices(env, std::filesystem::u8path(input), options, *layout);
#else
      return 0;
#endif
    } else {
      Ort::Session session(env, std::filesystem::u8path(input).c_str(), options);
    }
    // Reject a truncated or unsupported export before Sherpa sees the graph.
    Ort::SessionOptions check;
    check.SetIntraOpNumThreads(threads);
    check.SetGraphOptimizationLevel(ORT_DISABLE_ALL);
    check.AddConfigEntry("session.use_memory_mapped_ort_model", "1");
    check.AddConfigEntry("session.use_ort_model_bytes_for_initializers", "1");
    Ort::Session probe(env, std::filesystem::u8path(output).c_str(), check);
    if (layout && (probe.GetInputCount() != layout->inputs || probe.GetOutputCount() != 2 ||
                   probe.GetOverridableInitializerCount() != layout->matrices)) {
      return 0;
    }
    return 1;
  } catch (...) {
    return 0;
  }
}

}  // namespace

extern "C" SOTTO_EXPORT int32_t SottoExportOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  return ExportOrt(input, output, threads, nullptr);
}

#if defined(__APPLE__)
extern "C" SOTTO_EXPORT int32_t SottoExportGigaamV4Ort(
    const char *input, const char *output, int32_t threads) noexcept {
  constexpr MatrixLayout layout{ONNX_TENSOR_ELEMENT_DATA_TYPE_UINT8, 136, 2};
  return ExportOrt(input, output, threads, &layout);
}

extern "C" SOTTO_EXPORT int32_t SottoExportGigaamMultilingualOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  constexpr MatrixLayout layout{ONNX_TENSOR_ELEMENT_DATA_TYPE_INT8, 238, 3};
  return ExportOrt(input, output, threads, &layout);
}

extern "C" SOTTO_EXPORT int32_t SottoExportParakeetTdtOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  constexpr MatrixLayout layout{ONNX_TENSOR_ELEMENT_DATA_TYPE_UINT8, 217, 2};
  return ExportOrt(input, output, threads, &layout);
}

extern "C" SOTTO_EXPORT int32_t SottoExportParakeetUltraOrt(
    const char *input, const char *output, int32_t threads) noexcept {
  constexpr MatrixLayout layout{ONNX_TENSOR_ELEMENT_DATA_TYPE_UINT8, 218, 2};
  return ExportOrt(input, output, threads, &layout);
}
#endif

extern "C" SOTTO_EXPORT void *SottoGigaamCreate(
    const char *encoder, const char *advance, const char *tokenizer,
    int32_t threads, char *error, size_t error_size) noexcept {
  try {
    sherpa_onnx::OfflineRecognizerConfig config;
    config.model_config.num_threads = threads;
    config.model_config.provider = "cpu";
    auto &gigaam = config.model_config.gigaam;
    gigaam.encoder = encoder;
    gigaam.advance = advance;
    gigaam.tokenizer = tokenizer;
    auto recognizer = std::make_unique<Recognizer>();
#if defined(__APPLE__) && defined(__aarch64__)
    // The recognizer takes its own reference to this environment.
    auto env = CreateRuntimeEnv(threads);
#endif
    recognizer->engine = sherpa_onnx::CreateOfflineRecognizerGigaAM(config);
    return recognizer.release();
  } catch (const std::exception &exception) {
    ReportError(error, error_size, exception.what());
  } catch (...) {
    ReportError(error, error_size, "Unknown GigaAM initialization failure");
  }
  return nullptr;
}

extern "C" SOTTO_EXPORT const char *SottoGigaamDecode(
    void *handle, const float *samples, int32_t count, const char *language,
    char *error, size_t error_size) noexcept {
  auto &recognizer = *static_cast<Recognizer *>(handle);
  try {
    auto stream = recognizer.engine->CreateStream();
    stream->SetOption("language", language);
    stream->AcceptWaveform(16000, samples, count);
    auto *streams = stream.get();
    recognizer.engine->DecodeStreams(&streams, 1);
    recognizer.text = stream->GetResult().text;
    return recognizer.text.c_str();
  } catch (const std::exception &exception) {
    ReportError(error, error_size, exception.what());
  } catch (...) {
    ReportError(error, error_size, "Unknown GigaAM decoding failure");
  }
  return nullptr;
}

extern "C" SOTTO_EXPORT void SottoGigaamDestroy(void *handle) noexcept {
  delete static_cast<Recognizer *>(handle);
}
