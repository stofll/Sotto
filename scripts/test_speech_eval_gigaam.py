import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, Mock, patch

from gigaam_benchmark import run, verify_model_files


class GigaAMArtifactTest(unittest.TestCase):
    def test_rejects_modified_upstream_model_code(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            model_code = directory / "modeling_gigaam.py"
            original = b"# verified fixture\n"
            model_code.write_bytes(original)
            artifacts = {model_code.name: hashlib.sha256(original).hexdigest()}
            verify_model_files(directory, artifacts)

            model_code.write_bytes(b"# modified fixture\n")
            with self.assertRaisesRegex(ValueError, "checksum mismatch for modeling_gigaam.py"):
                verify_model_files(directory, artifacts)


class GigaAMBenchmarkTest(unittest.TestCase):
    def setUp(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.args = SimpleNamespace(
            dataset=directory, weights=directory, input=directory / "selection.jsonl",
            output=directory / "run.jsonl", split="development", model="gigaam-v4",
        )
        audio = b"prepared WAV fixture"
        (directory / "clip.wav").write_bytes(audio)
        self.audio_hash = hashlib.sha256(audio).hexdigest()
        wav = MagicMock()
        wav.__enter__.return_value = SimpleNamespace(
            format="WAV", subtype="PCM_16", channels=1, samplerate=16000,
            frames=16000, read=Mock(return_value=[0.0] * 16000),
        )
        self.torch = Mock(__version__="fixture")
        self.torch.inference_mode.return_value = lambda infer: infer
        transformers = Mock()
        model = transformers.AutoModel.from_pretrained.return_value.eval.return_value
        model.return_value = (None, None)
        model.model.decode.return_value = {"e2e": ["fixture transcript"]}
        self.enterContext(patch.dict("sys.modules", {
            "soundfile": SimpleNamespace(SoundFile=Mock(return_value=wav)),
            "torch": self.torch,
            "transformers": transformers,
        }))
        self.enterContext(patch("gigaam_benchmark.verify_model_files"))

    def write_selection(self, duration):
        row = {
            "id": "clip", "source": "fixture", "language": "en", "split": "development",
            "audio": {"path": "clip.wav", "sha256": self.audio_hash, "duration_seconds": duration},
        }
        self.args.input.write_text(json.dumps(row) + "\n", encoding="utf-8")

    def test_records_native_macos_timing_context(self):
        self.write_selection(1.0000005)
        with (
            patch("platform.system", return_value="Darwin"),
            patch("subprocess.check_output", return_value="Apple M4\n"),
        ):
            run(self.args)

        metadata, _, record, _ = map(json.loads, self.args.output.read_text(encoding="utf-8").splitlines())
        self.assertEqual((metadata["os"], metadata["cpu"]), ("macos", "Apple M4"))
        self.assertEqual(record["audio_seconds"], 1.0000005)

    def test_rejects_duration_mismatch_before_inference(self):
        self.write_selection(2.0)
        with self.assertRaisesRegex(ValueError, "Duration mismatch"):
            run(self.args)
        self.torch.from_numpy.assert_not_called()


if __name__ == "__main__":
    unittest.main()
