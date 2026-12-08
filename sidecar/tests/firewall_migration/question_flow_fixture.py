"""Static synthetic fixture/encoder driver; private framed stdio only, not pytest collection."""
import signal
import sys

# Bound the entire trusted helper, including imports; host independently bounds exchange.
signal.signal(signal.SIGALRM, lambda *_: sys.exit(1))
signal.alarm(12)
sys.dont_write_bytecode = True


def main():
    import importlib.util
    import json
    from pathlib import Path
    from ccie_sidecar.firewall_migration import analysis_protocol, question_candidate

    cap = 1024 * 1024
    mode = sys.argv[1] if len(sys.argv) == 2 else None
    if mode not in ('fixture', 'candidate'):
        raise ValueError()
    header = sys.stdin.buffer.read(4)
    if len(header) != 4:
        raise ValueError()
    size = int.from_bytes(header, 'big')
    if size > cap:
        raise ValueError()
    data = sys.stdin.buffer.read(size)
    if len(data) != size or sys.stdin.buffer.read(1):
        raise ValueError()
    request = json.loads(data)
    if mode == 'fixture':
        # Reuse only existing fixture functions, never collect or execute their tests.
        path = Path(__file__).with_name('test_question_candidate.py')
        spec = importlib.util.spec_from_file_location('owned_question_fixture', path)
        fixture = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(fixture)
        # Static fake FSSO declaration also exercises the distinct runtime-evidence requirement.
        raw = fixture.RAW.replace(b'config system settings\nend\n',
            b'config system settings\nend\nconfig user fsso\nedit collector\n'
            b'set server 192.0.2.10\nnext\nend\n')
        _, inputs = fixture.fixture(raw=raw)
        analysis_protocol.canonical_analysis_inputs(inputs)
        result = json.dumps(dict(source=raw.decode('ascii'), inputs=inputs),
                            sort_keys=True, separators=(',', ':')).encode()
    else:
        result = question_candidate.encode_candidate(
            request['source'].encode('ascii'), request['body'], request['inputs'],
            [request['proposal']]).analysis_inputs_bytes
    if not 0 < len(result) <= cap:
        raise ValueError()
    sys.stdout.buffer.write(len(result).to_bytes(4, 'big') + result)
    sys.stdout.buffer.flush()


if __name__ == '__main__':
    try:
        main()
    except BaseException:
        # No exception representation, traceback, or private operands on stderr/stdout.
        sys.exit(1)
