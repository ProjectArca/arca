// Zero-dependency Arca WebAssembly JS Runtime (Node.js & Browser).
// Provides console/time/math imports and zero-copy TypedArray views over linear memory.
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
      arca_sin: Math.sin,
      arca_cos: Math.cos,
      arca_tan: Math.tan,
      arca_asin: Math.asin,
      arca_acos: Math.acos,
      arca_atan2: Math.atan2,
      arca_pow: Math.pow,
      arca_exp: Math.exp,
      arca_log: Math.log,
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
    // Always re-read memory.buffer so views stay valid after memory.grow().
    u8View: (byteOffset, len) => new Uint8Array(memory.buffer, Number(byteOffset) >>> 0, Number(len)),
    i32View: (byteOffset, len) => new Int32Array(memory.buffer, Number(byteOffset) >>> 0, Number(len)),
    u32View: (byteOffset, len) => new Uint32Array(memory.buffer, Number(byteOffset) >>> 0, Number(len)),
    f32View: (byteOffset, len) => new Float32Array(memory.buffer, Number(byteOffset) >>> 0, Number(len)),
    f64View: (byteOffset, len) => new Float64Array(memory.buffer, Number(byteOffset) >>> 0, Number(len)),
  };
}
if (typeof module !== 'undefined' && module.exports) {
  module.exports = { loadArcaWasm };
}
