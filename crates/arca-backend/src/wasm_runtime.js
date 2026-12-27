// Zero-dependency Arca WebAssembly JS Runtime (Node.js & Browser).
// Inspired by GroundUpCoder/c-compiler's single-file portable WASM ABI.
async function loadArcaWasm(wasmSource, opts = {}) {
  const onPrint = opts.onPrint || ((s) => {
    if (typeof process !== 'undefined' && process.stdout) {
      process.stdout.write(s);
    } else {
      console.log(s);
    }
  });
  let memory = null;
  const decoder = new TextDecoder('utf-8');
  const readCStr = (ptr) => {
    if (!memory) return '';
    const u8 = new Uint8Array(memory.buffer);
    let end = ptr >>> 0;
    while (end < u8.length && u8[end] !== 0) end++;
    return decoder.decode(u8.subarray(ptr >>> 0, end));
  };
  const imports = {
    env: {
      arca_print_int: (v) => onPrint(String(v) + '\n'),
      arca_print_str: (ptr) => onPrint(readCStr(ptr) + '\n'),
      arca_time_ms: () => BigInt(Date.now()),
      ...(opts.env || {}),
    },
  };
  const bytes = wasmSource instanceof Uint8Array ? wasmSource : new Uint8Array(wasmSource);
  const { instance } = await WebAssembly.instantiate(bytes, imports);
  memory = instance.exports.memory;
  return {
    instance,
    exports: instance.exports,
    memory,
    readCStr,
    writeCStr: (str) => {
      const enc = new TextEncoder().encode(str + '\0');
      const ptr = instance.exports.arca_alloc(enc.length);
      new Uint8Array(memory.buffer).set(enc, ptr);
      return ptr;
    },
  };
}
if (typeof module !== 'undefined' && module.exports) {
  module.exports = { loadArcaWasm };
}
