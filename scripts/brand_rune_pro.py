"""Header-only RUNE PRO branding; invoke with .tmp/venv/Scripts/python.exe -I.

Run only AFTER the model download has finished and all model users are stopped.
Only four descriptive keys change; this does not establish model capabilities.
Installed gguf.scripts.gguf_set_metadata --help says 'Set a simple value'. Its
set_metadata uses gguf_scalar_to_np and rejects STRING/ARRAY fields, so it cannot
perform these string edits. We rebuild the header instead, copying all other
metadata and tensor information verbatim and streaming the complete data region.

--check is read-only (including SHA256), --self-test uses synthetic files only.
--library-check optionally runs GGUFReader in an isolated subprocess: no reader
or mmap can remain open in this process when Windows os.replace is called.
Temporary files are exclusively created beside the model; only our own is removed.
No network access or third-party package is needed unless --library-check is used.
"""
import argparse
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from dataclasses import dataclass
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    'general.name': 'RUNE PRO',
    'general.basename': 'rune-pro',
    'general.author': 'RUNE Project',
    'general.description': 'RUNE PRO 35B-A3B MoE 128K-context reasoning and coding model',
}
SCALARS = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
CHUNK = 8 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def exact(f, count):
    require(0 <= count <= os.fstat(f.fileno()).st_size - f.tell(), 'Truncated GGUF')
    data = f.read(count)
    require(len(data) == count, 'Short read')
    return data


def number(f, fmt):
    return struct.unpack('<' + fmt, exact(f, struct.calcsize('<' + fmt)))[0]


def skip(f, count):
    require(0 <= count <= os.fstat(f.fileno()).st_size - f.tell(), 'Truncated GGUF value')
    f.seek(count, os.SEEK_CUR)


def skip_string(f):
    skip(f, number(f, 'Q'))


def skip_value(f, kind):
    if kind in SCALARS:
        skip(f, SCALARS[kind])
    elif kind == 8:
        skip_string(f)
    elif kind == 9:
        element, count = number(f, 'I'), number(f, 'Q')
        if element in SCALARS:
            skip(f, SCALARS[element] * count)
        elif element == 8:
            require(count <= (os.fstat(f.fileno()).st_size - f.tell()) // 8, 'Truncated string array')
            for _ in range(count):
                skip_string(f)
        else:
            raise ValueError('Unsupported GGUF array element type (nested arrays are invalid): ' + str(element))
    else:
        raise ValueError('Unknown GGUF type: ' + str(kind))


@dataclass
class Entry:
    key: str
    start: int
    value: int
    end: int
    kind: int


@dataclass
class Header:
    entries: list
    tensors: int
    info_start: int
    info_end: int
    data_start: int
    alignment: int
    size: int
    architecture: str


def text_value(f, entry):
    require(entry.kind == 8, 'Expected STRING: ' + entry.key)
    f.seek(entry.value + 4)
    length = number(f, 'Q')
    require(length <= 1024 * 1024, 'Unexpectedly large descriptive string')
    return exact(f, length).decode('utf-8')


def parse(path):
    with open(path, 'rb') as f:
        size = os.fstat(f.fileno()).st_size
        require(exact(f, 4) == b'GGUF', 'Expected little-endian GGUF magic')
        require(number(f, 'I') == 3, 'Only little-endian GGUF version 3 is supported')
        tensors, count = number(f, 'Q'), number(f, 'Q')
        require(count <= size // 13 and tensors <= size // 24, 'Impossible header counts')
        entries, keys, alignment = [], set(), 32
        architecture = None
        for _ in range(count):
            start = f.tell()
            length = number(f, 'Q')
            require(length <= 1024 * 1024, 'Excessive metadata key length')
            key = exact(f, length).decode('utf-8')
            require(key not in keys, 'Duplicate metadata key: ' + key)
            keys.add(key)
            value = f.tell()
            kind = number(f, 'I')
            skip_value(f, kind)
            end = f.tell()
            entry = Entry(key, start, value, end, kind)
            entries.append(entry)
            if key == 'general.alignment':
                require(kind == 4, 'general.alignment must be UINT32')
                f.seek(value + 4)
                alignment = number(f, 'I')
                require(alignment > 0 and alignment & (alignment - 1) == 0,
                        'Alignment must be a positive power of two')
            if key == 'general.architecture':
                architecture = text_value(f, entry)
            if key in TARGETS:
                require(kind == 8, 'Branding key must already be STRING: ' + key)
            f.seek(end)
        require(architecture is not None and architecture != '', 'Missing architecture')
        info_start = f.tell()
        offsets = []
        for _ in range(tensors):
            skip_string(f)
            dimensions = number(f, 'I')
            require(1 <= dimensions <= 4, 'Invalid tensor dimension count')
            skip(f, dimensions * 8)
            number(f, 'I')  # Preserve opaque ggml type, never reinterpret it.
            offset = number(f, 'Q')
            require(offset % alignment == 0, 'Unaligned tensor offset')
            offsets.append(offset)
        info_end = f.tell()
        data_start = info_end + (-info_end % alignment)
        require(data_start <= size, 'Missing aligned data region')
        require(all(offset < size - data_start for offset in offsets), 'Tensor offset outside data')
        return Header(entries, tensors, info_start, info_end, data_start, alignment, size, architecture)


def string_bytes(text):
    data = text.encode('utf-8')
    return struct.pack('<Q', len(data)) + data


def encoded(text):
    return struct.pack('<I', 8) + string_bytes(text)


def copy_range(source, output, start, length):
    source.seek(start)
    while length:
        block = exact(source, min(CHUNK, length))
        output.write(block)
        length -= len(block)


def digest(path, start=0, length=None):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        f.seek(start)
        if length is None:
            length = os.fstat(f.fileno()).st_size - start
        while length:
            block = exact(f, min(CHUNK, length))
            h.update(block)
            length -= len(block)
    return h.hexdigest()


def same_range(a, b, left, right, length):
    a.seek(left)
    b.seek(right)
    while length:
        amount = min(CHUNK, length)
        require(exact(a, amount) == exact(b, amount), 'Preserved header bytes differ')
        length -= amount


def check_targets(path, header):
    entries = {e.key: e for e in header.entries}
    with open(path, 'rb') as f:
        for key, value in TARGETS.items():
            require(key in entries, 'Missing branding: ' + key)
            require(text_value(f, entries[key]) == value, 'Incorrect branding: ' + key)


def verify(source, candidate, before, after):
    check_targets(candidate, after)
    require(before.architecture == after.architecture, 'Architecture changed')
    require(before.tensors == after.tensors and before.alignment == after.alignment, 'Geometry changed')
    require(before.size - before.data_start == after.size - after.data_start, 'Data length changed')
    old = {e.key: e for e in before.entries}
    new = {e.key: e for e in after.entries}
    require(set(new) == set(old) | set(TARGETS), 'Unexpected metadata keys')
    require([e.key for e in before.entries if e.key not in TARGETS] ==
            [e.key for e in after.entries if e.key not in TARGETS], 'Metadata order changed')
    with open(source, 'rb') as a, open(candidate, 'rb') as b:
        for key, entry in old.items():
            if key not in TARGETS:
                other = new[key]
                require(entry.end - entry.value == other.end - other.value, 'Raw metadata length changed: ' + key)
                same_range(a, b, entry.start, other.start, entry.end - entry.start)
        require(before.info_end - before.info_start == after.info_end - after.info_start, 'Tensor info length changed')
        same_range(a, b, before.info_start, after.info_start, before.info_end - before.info_start)
    original_hash = digest(source, before.data_start)
    candidate_hash = digest(candidate, after.data_start)
    require(original_hash == candidate_hash, 'Tensor data SHA256 mismatch')
    return original_hash, candidate_hash


def stamp(path):
    s = path.stat()
    return (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)


def library_check(path, header):
    code = '''import sys
from gguf import GGUFReader
r = GGUFReader(sys.argv[1], 'r')
def value(k):
    f = r.fields[k]
    return bytes(f.parts[f.data[0]]).decode('utf-8')
assert len(r.tensors) == int(sys.argv[2])
assert value('general.architecture') == sys.argv[3]
for i in range(4, len(sys.argv), 2):
    assert value(sys.argv[i]) == sys.argv[i+1]
'''
    args = [sys.executable, '-I', '-c', code, str(path), str(header.tensors), header.architecture]
    for key, value in TARGETS.items():
        args.extend([key, value])
    subprocess.run(args, check=True, cwd=ROOT)


def report(path, header, whole_hash, tensor_hash):
    print('File:', path)
    print('Size (bytes):', header.size)
    print('Architecture:', header.architecture)
    print('File SHA256:', whole_hash)
    print('Tensor/data-region SHA256:', tensor_hash)


def local_path(path):
    path = Path(path)
    if not path.is_absolute():
        path = ROOT / path
    require(not path.is_symlink(), 'Refusing a symbolic-link model')
    path = path.resolve(strict=True)
    require(path.drive.lower() == ROOT.drive.lower() and not str(path).startswith('\\\\'), 'Only project-drive local paths allowed')
    require(path.is_file() and path.suffix.lower() == '.gguf', 'Expected a local .gguf file')
    require(path.stat().st_nlink == 1, 'Refusing multiply hard-linked model')
    return path


def brand(path, check=False, use_library=False):
    path = local_path(path)
    initial = stamp(path)
    before = parse(path)
    if check:
        check_targets(path, before)
        if use_library:
            library_check(path, before)
        tensor_hash, whole_hash = digest(path, before.data_start), digest(path)
        require(stamp(path) == initial, 'Model changed during read-only check')
        report(path, before, whole_hash, tensor_hash)
        return
    # Do not touch another invocation's temp file, even when a previous run failed.
    fd, name = tempfile.mkstemp(prefix='.' + path.name + '.brand-', suffix='.tmp', dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(fd, 'wb') as out, open(path, 'rb') as source:
            present = {e.key for e in before.entries}
            count = len(before.entries) + len(set(TARGETS) - present)
            out.write(struct.pack('<4sIQQ', b'GGUF', 3, before.tensors, count))
            for entry in before.entries:
                if entry.key in TARGETS:
                    out.write(string_bytes(entry.key) + encoded(TARGETS[entry.key]))
                else:
                    copy_range(source, out, entry.start, entry.end - entry.start)
            for key, text in TARGETS.items():
                if key not in present:
                    out.write(string_bytes(key) + encoded(text))
            copy_range(source, out, before.info_start, before.info_end - before.info_start)
            padding = -out.tell() % before.alignment
            # Bounded memory even if alignment is unusually large.
            while padding:
                n = min(CHUNK, padding)
                out.write(b'\0' * n)
                padding -= n
            copy_range(source, out, before.data_start, before.size - before.data_start)
            out.flush()
            os.fsync(out.fileno())
        after = parse(temporary)
        old_hash, new_hash = verify(path, temporary, before, after)
        if use_library:
            library_check(temporary, after)  # Child has exited, including all mmap handles.
        whole_hash = digest(temporary)
        require(stamp(path) == initial, 'Source changed; stop download/model users before branding')
        # All file and library-reader handles are closed before atomic replacement.
        os.replace(temporary, path)
        print('Verified and atomically replaced. Non-target raw metadata and tensor info unchanged.')
        print('Original tensor/data-region SHA256:', old_hash)
        print('New tensor/data-region SHA256:', new_hash)
        report(path, after, whole_hash, new_hash)
    finally:
        if temporary.exists():
            temporary.unlink()


class SyntheticTests(unittest.TestCase):
    def fixture(self, path, alignment=32, branded=False):
        metadata = {
            'general.architecture': encoded('synthetic_moe'),
            'general.alignment': struct.pack('<II', 4, alignment),
            'general.name': encoded('Original model'),
            'general.license': encoded('retain-license'),
            'general.source.url': encoded('https://example.invalid/original'),
            'tokenizer.tokens': struct.pack('<IIQ', 9, 8, 3) + b''.join(map(string_bytes, ['a', '', 'xyz'])),
            'test.array': struct.pack('<IIQiii', 9, 5, 3, -1, 2, 3),
            'test.empty': struct.pack('<IIQ', 9, 8, 0),
        }
        if branded:
            metadata.update({key: encoded(value) for key, value in TARGETS.items()})
        header = struct.pack('<4sIQQ', b'GGUF', 3, 1, len(metadata))
        header += b''.join(string_bytes(k) + v for k, v in metadata.items())
        header += string_bytes('test.weight') + struct.pack('<IQIQ', 1, 16, 0, 0)
        header += b'\0' * (-len(header) % alignment)
        path.write_bytes(header + bytes(range(256)) * 3)

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix='brand-self-test-', dir=ROOT / '.tmp')
        self.addCleanup(self.directory.cleanup)
        self.path = Path(self.directory.name) / 'synthetic.gguf'

    def test_rewrite_arrays_alignment_attribution_and_idempotence(self):
        for alignment in (16, 32, 64, 256):
            self.fixture(self.path, alignment)
            before = parse(self.path)
            original = self.path.read_bytes()
            sentinel = self.path.with_name(self.path.name + '.metadata.tmp')
            sentinel.write_bytes(b'do not delete')
            brand(self.path)
            after = parse(self.path)
            check_targets(self.path, after)
            self.assertEqual(original[before.data_start:], self.path.read_bytes()[after.data_start:])
            self.assertEqual(sentinel.read_bytes(), b'do not delete')
            snapshot = self.path.read_bytes()
            brand(self.path)
            brand(self.path, check=True)
            self.assertEqual(snapshot, self.path.read_bytes())

    def test_failure_leaves_original_and_cleans_owned_temp(self):
        for operation in ('verify', 'os.replace', 'library_check'):
            self.fixture(self.path)
            original = self.path.read_bytes()
            with mock.patch(__name__ + '.' + operation, side_effect=RuntimeError('injected')):
                with self.assertRaises(RuntimeError):
                    brand(self.path, use_library=(operation == 'library_check'))
            self.assertEqual(original, self.path.read_bytes())
            self.assertEqual(list(self.path.parent.glob('.*.brand-*.tmp')), [])

    def test_corruption_rejected(self):
        self.fixture(self.path)
        original = self.path.read_bytes()
        for damaged in (original[:20], original[:-770], b'GGUF' + struct.pack('<I', 2) + original[8:]):
            self.path.write_bytes(damaged)
            with self.assertRaises(ValueError):
                brand(self.path)
            self.assertEqual(damaged, self.path.read_bytes())

    def test_check_is_readonly_and_rejects_unbranded(self):
        self.fixture(self.path)
        with self.assertRaises(ValueError):
            brand(self.path, check=True)
        self.fixture(self.path, branded=True)
        original = stamp(self.path)
        brand(self.path, check=True)
        self.assertEqual(original, stamp(self.path))

    def test_verifier_rejects_tensor_and_attribution_changes(self):
        self.fixture(self.path, branded=True)
        other = self.path.with_name('candidate.gguf')
        before = parse(self.path)
        for marker in (b'retain-license', bytes(range(32))):
            raw = self.path.read_bytes()
            position = raw.index(marker)
            raw = raw[:position] + bytes([raw[position] ^ 1]) + raw[position + 1:]
            other.write_bytes(raw)
            with self.assertRaises(ValueError):
                verify(self.path, other, before, parse(other))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('model', nargs='?', default=str(ROOT / 'models' / 'rune-pro.gguf'))
    parser.add_argument('--check', action='store_true', help='Read-only branding validation and hashes')
    parser.add_argument('--library-check', action='store_true', help='Also validate using gguf in a separate process')
    parser.add_argument('--self-test', action='store_true', help='Synthetic tests only; never reads a real model')
    args = parser.parse_args()
    if args.self_test:
        result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(SyntheticTests))
        return 0 if result.wasSuccessful() else 1
    brand(args.model, args.check, args.library_check)
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        print('ERROR:', exc, file=sys.stderr)
        sys.exit(1)
