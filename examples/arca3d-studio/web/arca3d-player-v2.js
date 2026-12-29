// Arca3D v2 WebGL2 PBR + Soft Shadow Map + 3D Line/Gizmo Player (zero dependencies).
// Consumes the 64-bit-compatible `ACD3` v2 binary command buffer zero-copy from WASM linear memory.
(function (root) {
  'use strict';

  const MAGIC = 0x33444341;
  const VER = 2;
  const OP_CLEAR = 1;
  const OP_SET_CAMERA = 2;
  const OP_SET_LIGHTS = 3;
  const OP_UPLOAD_MESH = 4;
  const OP_UPLOAD_TEXTURE = 5;
  const OP_UPLOAD_MATERIALS = 6;
  const OP_DRAW_INSTANCED_PBR = 7;
  const OP_DRAW_LINES = 8;
  const OP_UPLOAD_SKIN = 9;
  const OP_SET_BONES = 10;
  const SHADOW_SIZE = 2048;

  const SHADOW_VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 aPos;
layout(location=3) in vec4 aM0;
layout(location=4) in vec4 aM1;
layout(location=5) in vec4 aM2;
layout(location=6) in vec4 aM3;
uniform mat4 uLightVP;
void main() {
  mat4 model = mat4(aM0, aM1, aM2, aM3);
  gl_Position = uLightVP * (model * vec4(aPos, 1.0));
}`;

  const SHADOW_FS = `#version 300 es
precision highp float;
void main() {}`;

  const PBR_VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 aPos;
layout(location=1) in vec3 aNrm;
layout(location=2) in vec2 aUv;
layout(location=3) in vec4 aM0;
layout(location=4) in vec4 aM1;
layout(location=5) in vec4 aM2;
layout(location=6) in vec4 aM3;
layout(location=7) in vec4 aCol;
layout(location=8) in vec4 aJoints;
layout(location=9) in vec4 aWeights;
uniform mat4 uViewProj;
uniform mat4 uLightVP;
uniform int uUseSkin;
uniform mat4 uBones[64];
out vec3 vWorldPos;
out vec3 vWorldNrm;
out vec4 vShadowPos;
out vec4 vTint;
out vec2 vUv;
void main() {
  vec4 lp = vec4(aPos, 1.0);
  vec3 ln = aNrm;
  if (uUseSkin != 0) {
    mat4 sm = uBones[min(int(aJoints.x), 63)] * aWeights.x + uBones[min(int(aJoints.y), 63)] * aWeights.y
            + uBones[min(int(aJoints.z), 63)] * aWeights.z + uBones[min(int(aJoints.w), 63)] * aWeights.w;
    lp = sm * lp;
    ln = normalize((sm * vec4(ln, 0.0)).xyz);
  }
  mat4 model = mat4(aM0, aM1, aM2, aM3);
  vec4 wp = model * lp;
  vWorldPos = wp.xyz;
  vec3 c0 = aM0.xyz, c1 = aM1.xyz, c2 = aM2.xyz;
  mat3 invNrm = mat3(c0 / max(dot(c0, c0), 1e-6), c1 / max(dot(c1, c1), 1e-6), c2 / max(dot(c2, c2), 1e-6));
  vWorldNrm = normalize(invNrm * ln);
  vShadowPos = uLightVP * wp;
  vTint = aCol;
  vUv = aUv;
  gl_Position = uViewProj * wp;
}`;

  const PBR_FS = `#version 300 es
precision highp float;
in vec3 vWorldPos;
in vec3 vWorldNrm;
in vec4 vShadowPos;
in vec4 vTint;
in vec2 vUv;
uniform vec3 uCamPos;
uniform vec4 uSunDirInt;
uniform vec4 uSunColFogD;
uniform vec3 uSkyCol;
uniform vec3 uGndCol;
uniform vec3 uFogCol;
uniform int uPointCount;
uniform vec4 uPointPosR[8];
uniform vec4 uPointColI[8];
uniform vec4 uAlbedo;
uniform vec3 uMRA;
uniform int uMatFlags;
uniform vec4 uEmissive;
uniform sampler2D uShadowMap;
uniform sampler2D uAlbedoTex;
uniform sampler2D uNormalTex;
out vec4 fragColor;

float distGGX(float ndh, float r) {
  float a = r * r, a2 = a * a;
  float d = ndh * ndh * (a2 - 1.0) + 1.0;
  return a2 / max(3.14159265 * d * d, 0.0001);
}
float geomSchlick(float ndv, float r) {
  float k = ((r + 1.0) * (r + 1.0)) / 8.0;
  return ndv / max(ndv * (1.0 - k) + k, 0.0001);
}
vec3 fresnel(float ct, vec3 f0) {
  return f0 + (1.0 - f0) * pow(clamp(1.0 - ct, 0.0, 1.0), 5.0);
}
vec3 pbrLight(vec3 N, vec3 V, vec3 L, vec3 rad, vec3 albedo, float met, float rough, vec3 f0) {
  float ndl = max(dot(N, L), 0.0);
  if (ndl <= 0.0001) return vec3(0.0);
  vec3 H = normalize(V + L);
  float ndv = max(dot(N, V), 0.001);
  float D = distGGX(max(dot(N, H), 0.0), rough);
  float G = geomSchlick(ndv, rough) * geomSchlick(ndl, rough);
  vec3 F = fresnel(max(dot(H, V), 0.0), f0);
  vec3 spec = (D * G * F) / max(4.0 * ndv * ndl, 0.001);
  vec3 kd = (1.0 - F) * (1.0 - met);
  return (kd * albedo / 3.14159265 + spec) * rad * ndl;
}
float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}
float vnoise2(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash21(i), hash21(i + vec2(1.0, 0.0)), f.x), mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), f.x), f.y);
}
float fbm2(vec2 p) {
  float v = 0.0, a = 0.5;
  for (int i = 0; i < 4; i++) { v += a * vnoise2(p); p = p * 2.07 + vec2(17.1, 31.7); a *= 0.5; }
  return v;
}
vec3 perturbBump(vec3 N, vec3 wp, float h, float amp) {
  vec3 dpdx = dFdx(wp), dpdy = dFdy(wp);
  float dhdx = dFdx(h), dhdy = dFdy(h);
  vec3 r1 = cross(dpdy, N), r2 = cross(N, dpdx);
  float det = dot(dpdx, r1);
  if (abs(det) < 1e-8) return N;
  vec3 grad = ((det > 0.0 ? 1.0 : -1.0) * (dhdx * r1 + dhdy * r2)) / max(abs(det), 1e-6);
  float gl = length(grad);
  if (gl > 1.0) grad /= gl;
  return normalize(N - amp * grad);
}
vec3 applyNormalMap(vec3 N, vec3 wp, vec2 uv, vec3 mn) {
  vec3 dp1 = dFdx(wp), dp2 = dFdy(wp);
  vec2 duv1 = dFdx(uv), duv2 = dFdy(uv);
  vec3 dp2p = cross(dp2, N), dp1p = cross(N, dp1);
  vec3 T = dp2p * duv1.x + dp1p * duv2.x;
  vec3 B = dp2p * duv1.y + dp1p * duv2.y;
  float im = inversesqrt(max(dot(T, T), dot(B, B)) + 1e-8);
  return normalize(mat3(T * im, B * im, N) * mn);
}
void main() {
  vec3 N = normalize(vWorldNrm);
  if (!gl_FrontFacing && (uMatFlags & 1) != 0) N = -N;
  vec3 V = normalize(uCamPos - vWorldPos);
  vec3 base = uAlbedo.rgb * vTint.rgb;
  float alpha = uAlbedo.a * vTint.a;
  if (((uMatFlags >> 12) & 255) != 0) {
    vec4 ts = texture(uAlbedoTex, vUv);
    base *= pow(max(ts.rgb, vec3(0.0)), vec3(2.2));
    alpha *= ts.a;
  }
  if (((uMatFlags >> 20) & 255) != 0) {
    N = applyNormalMap(N, vWorldPos, vUv, texture(uNormalTex, vUv).xyz * 2.0 - 1.0);
  }
  if ((uMatFlags & 2) != 0) { fragColor = vec4(base + uEmissive.rgb * uEmissive.w, alpha); return; }
  if ((uMatFlags & 16) != 0) {
    vec2 coord = vWorldPos.xz;
    vec2 g1 = abs(fract(coord - 0.5) - 0.5) / max(fwidth(coord), vec2(0.0005));
    float minor = 1.0 - min(min(g1.x, g1.y), 1.0);
    vec2 g5 = abs(fract(coord * 0.2 - 0.5) - 0.5) / max(fwidth(coord * 0.2), vec2(0.0005));
    float major = 1.0 - min(min(g5.x, g5.y), 1.0);
    float fade = exp(-length(coord) * 0.025);
    base += vec3(0.07, 0.12, 0.20) * minor * 0.45 * fade + vec3(0.14, 0.28, 0.48) * major * 0.85 * fade;
  }
  float met = clamp(uMRA.x, 0.0, 1.0);
  float rough = clamp(uMRA.y, 0.05, 1.0);
  float aoMod = uMRA.z;
  vec3 extraEmissive = vec3(0.0);
  float sssAmt = 0.0;
  int surfMode = (uMatFlags >> 8) & 15;
  if (surfMode > 0) {
    vec2 uv = vUv;
    vec2 wp2 = vWorldPos.xy * 11.0 + vWorldPos.zy * 7.0;
    if (surfMode == 1 || surfMode == 7) {
      float pores = vnoise2(uv * 85.0) * 0.55 + vnoise2(wp2 * 14.0) * 0.45;
      float blotch = fbm2(wp2 * 2.0);
      base *= mix(vec3(0.95, 0.91, 0.89), vec3(1.03, 1.01, 0.99), blotch);
      rough = clamp(rough + (pores - 0.5) * 0.10, 0.34, 0.72);
      N = perturbBump(N, vWorldPos, pores, 0.035);
      sssAmt = 0.46;
      if (surfMode == 7) {
        vec2 ruv = vec2(uv.x * 4.0, uv.y * 2.2);
        float d1 = abs(fract(ruv.x + ruv.y) - 0.5);
        float d2 = abs(fract(ruv.x - ruv.y) - 0.5);
        float jitter = (vnoise2(uv * 16.0) - 0.5) * 0.04;
        float line = max(1.0 - smoothstep(0.018, 0.056, d1 + jitter), 1.0 - smoothstep(0.018, 0.056, d2 - jitter));
        float mask = smoothstep(0.10, 0.24, uv.y) * (1.0 - smoothstep(0.76, 0.90, uv.y));
        float glow = line * mask;
        float core = smoothstep(0.55, 0.95, glow);
        vec3 rcol = mix(vec3(1.0, 0.36, 0.04), vec3(1.0, 0.88, 0.42), core);
        extraEmissive += rcol * glow * 1.75 * max(uEmissive.w, 1.0);
        base = mix(base, vec3(0.92, 0.48, 0.18), glow * 0.40);
      }
    } else if (surfMode == 2) {
      float hammer = fbm2(wp2 * 2.1);
      float micro = fbm2(wp2 * 5.8 + vec2(4.2, 9.1));
      float edgeWear = smoothstep(0.56, 0.78, hammer);
      float h = hammer * 0.72 + micro * 0.28;
      base *= mix(0.74, 1.18, h);
      base = mix(base, base * vec3(1.14, 1.12, 1.08), edgeWear * 0.35);
      rough = clamp(rough + (0.52 - hammer) * 0.26 - edgeWear * 0.12, 0.16, 0.62);
      aoMod *= mix(0.84, 1.04, hammer);
      N = perturbBump(N, vWorldPos, h, 0.065);
    } else if (surfMode == 3) {
      float grain = fbm2(wp2 * 5.2);
      float wear = fbm2(wp2 * 1.9);
      base *= mix(0.78, 1.16, wear * 0.70 + grain * 0.30);
      rough = clamp(rough + (grain - 0.5) * 0.16 - (wear - 0.5) * 0.12, 0.38, 0.84);
      N = perturbBump(N, vWorldPos, grain * 0.6 + wear * 0.4, 0.07);
    } else if (surfMode == 4) {
      vec2 tw = uv * vec2(26.0, 34.0);
      float dir = (fract(floor(tw.x) * 0.5) > 0.25) ? 1.0 : -1.0;
      float chev = 0.5 + 0.5 * sin((tw.y + dir * fract(tw.x) * 2.2) * 6.28318);
      base *= mix(0.78, 1.14, chev) * mix(0.92, 1.06, vnoise2(tw * 0.6));
      rough = clamp(rough + (0.5 - chev) * 0.14, 0.60, 0.95);
      N = perturbBump(N, vWorldPos, chev, 0.16);
    } else if (surfMode == 5) {
      float strand = vnoise2(vec2(uv.x * 42.0, uv.y * 4.0));
      float fine = vnoise2(vec2(uv.x * 96.0, uv.y * 7.0));
      float tipGrad = smoothstep(0.08, 0.92, uv.y);
      base = mix(base * vec3(0.48, 0.46, 0.44), base * vec3(1.24, 1.22, 1.18), tipGrad * 0.78 + strand * 0.22);
      base *= mix(0.84, 1.12, fine);
      rough = clamp(rough + (0.5 - strand) * 0.16, 0.40, 0.84);
      N = perturbBump(N, vWorldPos, strand * 0.7 + fine * 0.3, 0.11);
    } else if (surfMode == 6) {
      float ring = 0.5 + 0.5 * sin(uv.y * 26.0 * 6.28318 + fbm2(uv * 8.0) * 1.8);
      float flute = vnoise2(vec2(uv.x * 32.0, uv.y * 5.0));
      float darkRoot = smoothstep(0.0, 0.25, uv.y);
      base *= mix(0.64, 1.12, ring * 0.50 + flute * 0.25 + darkRoot * 0.25);
      rough = clamp(rough + (0.5 - ring) * 0.20, 0.32, 0.76);
      N = perturbBump(N, vWorldPos, ring * 0.75 + flute * 0.25, 0.18);
    }
  }
  vec3 f0 = mix(vec3(0.04), base, met);
  float shadow = 1.0;
  if ((uMatFlags & 8) != 0) {
    vec3 sp = vShadowPos.xyz / max(vShadowPos.w, 0.0001) * 0.5 + 0.5;
    if (sp.x > 0.002 && sp.x < 0.998 && sp.y > 0.002 && sp.y < 0.998 && sp.z > 0.0 && sp.z < 1.0) {
      float bias = 0.0025;
      float acc = 0.0;
      float texel = 1.0 / 2048.0;
      for (int oy = -1; oy <= 1; oy++) {
        for (int ox = -1; ox <= 1; ox++) {
          float d = texture(uShadowMap, sp.xy + vec2(ox, oy) * texel * 1.3).r;
          acc += (sp.z - bias <= d) ? 1.0 : 0.0;
        }
      }
      shadow = mix(0.24, 1.0, acc / 9.0);
    }
  }
  vec3 Lsun = normalize(uSunDirInt.xyz);
  vec3 col;
  if ((uMatFlags & 32) != 0) {
    float ndl = dot(N, Lsun);
    float ndv = max(dot(N, V), 0.0);
    float cel = smoothstep(0.05, 0.14, ndl * shadow);
    vec3 shadowTint = mix(vec3(0.66, 0.65, 0.80), vec3(1.06, 1.04, 1.02), cel);
    vec3 H = normalize(V + Lsun);
    float specBand = smoothstep(0.72, 0.84, pow(max(dot(N, H), 0.0), mix(18.0, 48.0, 1.0 - rough))) * (0.28 + 0.55 * met) * cel;
    float rim = smoothstep(0.58, 0.80, 1.0 - ndv) * (0.22 + 0.25 * cel);
    float ink = mix(0.42, 1.0, smoothstep(0.10, 0.24, ndv));
    vec3 ptSum = vec3(0.0);
    for (int i = 0; i < 8; i++) {
      if (i >= uPointCount) break;
      vec3 lp = uPointPosR[i].xyz - vWorldPos;
      float d = length(lp);
      float rr = max(uPointPosR[i].w, 0.1);
      if (d < rr) {
        float att = pow(clamp(1.0 - d / rr, 0.0, 1.0), 2.0) / (1.0 + 0.2 * d * d);
        float pndl = smoothstep(0.0, 0.35, max(dot(N, lp / max(d, 0.0001)), 0.0));
        ptSum += base * uPointColI[i].rgb * (uPointColI[i].w * 0.28 * att * pndl);
      }
    }
    col = (base * shadowTint * uSunColFogD.rgb + uSunColFogD.rgb * specBand + uSkyCol * rim + ptSum) * ink + uEmissive.rgb * uEmissive.w;
  } else {
    vec3 Lo = pbrLight(N, V, Lsun, uSunColFogD.rgb * uSunDirInt.w, base, met, rough, f0) * shadow;
    for (int i = 0; i < 8; i++) {
      if (i >= uPointCount) break;
      vec3 lp = uPointPosR[i].xyz - vWorldPos;
      float d = length(lp);
      float rr = max(uPointPosR[i].w, 0.1);
      if (d < rr) {
        float att = pow(clamp(1.0 - d / rr, 0.0, 1.0), 2.0) / (1.0 + 0.15 * d * d);
        Lo += pbrLight(N, V, lp / max(d, 0.0001), uPointColI[i].rgb * uPointColI[i].w * att, base, met, rough, f0);
      }
    }
    vec3 amb = mix(uGndCol, uSkyCol, 0.5 + 0.5 * N.y);
    vec3 R = reflect(-V, N);
    vec3 envSpec = mix(uGndCol * 0.8, uSkyCol * 1.85, clamp(R.y * 0.5 + 0.5, 0.0, 1.0));
    vec3 Fe = fresnel(max(dot(N, V), 0.0), f0);
    vec3 ambPart = ((1.0 - Fe) * (1.0 - met) * base * amb + Fe * envSpec * (1.0 - rough * 0.72)) * aoMod;
    if (sssAmt > 0.01) {
      float wrap = clamp((dot(N, Lsun) + 0.55) / 1.55, 0.0, 1.0);
      float termBand = wrap * (1.0 - clamp(dot(N, Lsun), 0.0, 1.0));
      Lo += base * vec3(1.0, 0.44, 0.30) * (termBand * sssAmt * uSunDirInt.w * 0.36 * mix(0.45, 1.0, shadow));
    }
    if (surfMode == 5) {
      float sheen = pow(1.0 - max(dot(N, V), 0.0), 3.0);
      ambPart += base * uSkyCol * (sheen * 0.55);
    }
    col = ambPart + Lo + uEmissive.rgb * uEmissive.w + extraEmissive;
  }
  float dist = length(uCamPos - vWorldPos);
  col = mix(col, uFogCol, clamp(1.0 - exp(-dist * dist * uSunColFogD.w * uSunColFogD.w), 0.0, 1.0));
  col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);
  fragColor = vec4(pow(clamp(col, 0.0, 1.0), vec3(1.0 / 2.2)), uAlbedo.a * vTint.a);
}`;

  const LINE_VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 aPos;
layout(location=1) in uint aRgba;
uniform mat4 uViewProj;
out vec4 vCol;
void main() {
  gl_Position = uViewProj * vec4(aPos, 1.0);
  vCol = vec4(float((aRgba>>24u)&255u)/255.0, float((aRgba>>16u)&255u)/255.0, float((aRgba>>8u)&255u)/255.0, float(aRgba&255u)/255.0);
}`;
  const LINE_FS = `#version 300 es
precision highp float;
in vec4 vCol;
out vec4 fragColor;
void main() { fragColor = vCol; }`;

  function compile(gl, type, src) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
    return s;
  }
  function link(gl, vs, fs) {
    const p = gl.createProgram();
    gl.attachShader(p, compile(gl, gl.VERTEX_SHADER, vs));
    gl.attachShader(p, compile(gl, gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
    return p;
  }

  function createArca3DPlayerV2(canvas, wasmMod, opts = {}) {
    const gl = canvas.getContext('webgl2', { antialias: true, powerPreference: 'high-performance', depth: true });
    if (!gl) throw new Error('WebGL2 required');

    const shProg = link(gl, SHADOW_VS, SHADOW_FS);
    const pbrProg = link(gl, PBR_VS, PBR_FS);
    const lineProg = link(gl, LINE_VS, LINE_FS);

    // Shadow map FBO
    const shadowTex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, shadowTex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.DEPTH_COMPONENT24, SHADOW_SIZE, SHADOW_SIZE, 0, gl.DEPTH_COMPONENT, gl.UNSIGNED_INT, null);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    const shadowFbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, shadowFbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, shadowTex, 0);
    gl.drawBuffers([gl.NONE]);
    gl.readBuffer(gl.NONE);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);

    const lineVao = gl.createVertexArray();
    const lineVbo = gl.createBuffer();
    gl.bindVertexArray(lineVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, lineVbo);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 16, 0);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribIPointer(1, 1, gl.UNSIGNED_INT, 16, 12);
    gl.bindVertexArray(null);

    const meshes = new Map();
    const textures = new Map();
    const mats = [];
    const mkTex1 = (rgba) => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(rgba));
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      return t;
    };
    const defaultWhiteTex = mkTex1([255, 255, 255, 255]);
    const defaultNormalTex = mkTex1([128, 128, 255, 255]);
    const loc = {
      shLightVP: gl.getUniformLocation(shProg, 'uLightVP'),
      vp: gl.getUniformLocation(pbrProg, 'uViewProj'),
      lvp: gl.getUniformLocation(pbrProg, 'uLightVP'),
      useSkin: gl.getUniformLocation(pbrProg, 'uUseSkin'),
      bones: gl.getUniformLocation(pbrProg, 'uBones'),
      cam: gl.getUniformLocation(pbrProg, 'uCamPos'),
      sunD: gl.getUniformLocation(pbrProg, 'uSunDirInt'),
      sunC: gl.getUniformLocation(pbrProg, 'uSunColFogD'),
      sky: gl.getUniformLocation(pbrProg, 'uSkyCol'),
      gnd: gl.getUniformLocation(pbrProg, 'uGndCol'),
      fog: gl.getUniformLocation(pbrProg, 'uFogCol'),
      pcnt: gl.getUniformLocation(pbrProg, 'uPointCount'),
      pPos: gl.getUniformLocation(pbrProg, 'uPointPosR'),
      pCol: gl.getUniformLocation(pbrProg, 'uPointColI'),
      albedo: gl.getUniformLocation(pbrProg, 'uAlbedo'),
      mra: gl.getUniformLocation(pbrProg, 'uMRA'),
      mflags: gl.getUniformLocation(pbrProg, 'uMatFlags'),
      emiss: gl.getUniformLocation(pbrProg, 'uEmissive'),
      shMap: gl.getUniformLocation(pbrProg, 'uShadowMap'),
      albedoTex: gl.getUniformLocation(pbrProg, 'uAlbedoTex'),
      normalTex: gl.getUniformLocation(pbrProg, 'uNormalTex'),
      lineVP: gl.getUniformLocation(lineProg, 'uViewProj'),
    };

    function uploadTexture(id, w, h, fmt, ptr, len) {
      if (fmt !== 0 || w <= 0 || h <= 0) return;
      let t = textures.get(id);
      if (!t) { t = gl.createTexture(); textures.set(id, t); }
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(wasmMod.memory.buffer, ptr, w * h * 4));
      gl.generateMipmap(gl.TEXTURE_2D);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT);
    }

    function uploadSkin(id, sptr, sbytes) {
      const m = meshes.get(id);
      if (!m || !sbytes) return;
      if (!m.sbo) m.sbo = gl.createBuffer();
      gl.bindVertexArray(m.vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, m.sbo);
      gl.bufferData(gl.ARRAY_BUFFER, new Uint8Array(wasmMod.memory.buffer, sptr, sbytes), gl.STATIC_DRAW);
      gl.enableVertexAttribArray(8); gl.vertexAttribPointer(8, 4, gl.FLOAT, false, 32, 0);
      gl.enableVertexAttribArray(9); gl.vertexAttribPointer(9, 4, gl.FLOAT, false, 32, 16);
      gl.bindVertexArray(null);
      m.hasSkin = true;
    }

    function uploadMesh(id, vptr, vbytes, iptr, icount) {
      let m = meshes.get(id);
      if (!m) {
        m = { vao: gl.createVertexArray(), vbo: gl.createBuffer(), ibo: gl.createBuffer(), mbo: gl.createBuffer(), cbo: gl.createBuffer(), icount: 0 };
        gl.bindVertexArray(m.vao);
        gl.bindBuffer(gl.ARRAY_BUFFER, m.vbo);
        gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 32, 0);
        gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 32, 12);
        gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 32, 24);
        gl.bindBuffer(gl.ARRAY_BUFFER, m.mbo);
        for (let k = 0; k < 4; k++) {
          gl.enableVertexAttribArray(3 + k);
          gl.vertexAttribPointer(3 + k, 4, gl.FLOAT, false, 64, k * 16);
          gl.vertexAttribDivisor(3 + k, 1);
        }
        gl.bindBuffer(gl.ARRAY_BUFFER, m.cbo);
        gl.enableVertexAttribArray(7);
        gl.vertexAttribPointer(7, 4, gl.FLOAT, false, 16, 0);
        gl.vertexAttribDivisor(7, 1);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, m.ibo);
        gl.bindVertexArray(null);
        meshes.set(id, m);
      }
      gl.bindBuffer(gl.ARRAY_BUFFER, m.vbo);
      gl.bufferData(gl.ARRAY_BUFFER, new Uint8Array(wasmMod.memory.buffer, vptr, vbytes), gl.STATIC_DRAW);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, m.ibo);
      gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array(wasmMod.memory.buffer, iptr, icount), gl.STATIC_DRAW);
      m.icount = icount;
    }

    function resize() {
      const dpr = Math.min(window.devicePixelRatio || 1, opts.maxDpr || 2);
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
      return { width: canvas.clientWidth, height: canvas.clientHeight, physW: w, physH: h };
    }

    function execute(cmdPtrBig) {
      const base = Number(cmdPtrBig) >>> 0;
      const u32 = new Uint32Array(wasmMod.memory.buffer, base);
      const f32 = new Float32Array(wasmMod.memory.buffer, base);
      if (u32[0] !== MAGIC || u32[1] !== VER) return;
      const count = u32[2];
      let clearCol = [0.04, 0.055, 0.09, 1];
      let vp = null, cam = [0, 0, 0], lightPtr = 0;
      const draws = [];
      let lineVerts = 0, linePtr = 0;
      let activeBones = null;

      let c = 8;
      for (let i = 0; i < count; i++) {
        const op = u32[c];
        if (op === OP_CLEAR) { clearCol = [f32[c+1], f32[c+2], f32[c+3], f32[c+4]]; c += 5; }
        else if (op === OP_SET_CAMERA) { vp = f32.subarray(c+1, c+17); cam = [f32[c+17], f32[c+18], f32[c+19]]; c += 22; }
        else if (op === OP_SET_LIGHTS) { lightPtr = u32[c+1] >>> 0; c += 3; }
        else if (op === OP_UPLOAD_MESH) { uploadMesh(u32[c+1], u32[c+2]>>>0, u32[c+4], u32[c+5]>>>0, u32[c+7]); c += 8; }
        else if (op === OP_UPLOAD_TEXTURE) { uploadTexture(u32[c+1], u32[c+2], u32[c+3], u32[c+4], u32[c+5]>>>0, u32[c+7]); c += 8; }
        else if (op === OP_UPLOAD_SKIN) { uploadSkin(u32[c+1], u32[c+2]>>>0, u32[c+4]); c += 5; }
        else if (op === OP_SET_BONES) {
          const bc = Math.min(u32[c+1], 64);
          const bp = u32[c+2] >>> 0;
          activeBones = bc > 0 ? new Float32Array(wasmMod.memory.buffer, bp, bc * 16) : null;
          c += 4;
        }
        else if (op === OP_UPLOAD_MATERIALS) {
          const mc = u32[c+1], mp = u32[c+2] >>> 0;
          const mf = new Float32Array(wasmMod.memory.buffer, mp, mc * 12);
          const mu = new Uint32Array(wasmMod.memory.buffer, mp, mc * 12);
          mats.length = mc;
          for (let k = 0; k < mc; k++) {
            const b = k * 12;
            mats[k] = {
              albedo: [mf[b], mf[b+1], mf[b+2], mf[b+3]],
              mra: [mf[b+4], mf[b+5], mf[b+6]],
              flags: mu[b+7],
              emiss: [mf[b+8], mf[b+9], mf[b+10], mf[b+11]]
            };
          }
          c += 4;
        }
        else if (op === OP_DRAW_INSTANCED_PBR) {
          draws.push({ meshId: u32[c+1], matId: u32[c+2], inst: u32[c+3], flags: u32[c+4], mptr: u32[c+5]>>>0, cptr: u32[c+7]>>>0, bones: activeBones });
          c += 9;
        }
        else if (op === OP_DRAW_LINES) { lineVerts = u32[c+1]; linePtr = u32[c+2] >>> 0; c += 4; }
        else break;
      }

      if (!vp || !lightPtr) return;
      const lf = new Float32Array(wasmMod.memory.buffer, lightPtr, 100);
      const lu = new Uint32Array(wasmMod.memory.buffer, lightPtr, 100);
      const lightVP = lf.subarray(20, 36);

      // Pass 1: Shadow map
      gl.bindFramebuffer(gl.FRAMEBUFFER, shadowFbo);
      gl.viewport(0, 0, SHADOW_SIZE, SHADOW_SIZE);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      gl.enable(gl.DEPTH_TEST);
      gl.enable(gl.CULL_FACE);
      gl.useProgram(shProg);
      gl.uniformMatrix4fv(loc.shLightVP, false, lightVP);
      for (const d of draws) {
        if (!(d.flags & 1)) continue;
        const m = meshes.get(d.meshId);
        if (!m) continue;
        gl.bindBuffer(gl.ARRAY_BUFFER, m.mbo);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(wasmMod.memory.buffer, d.mptr, d.inst * 16), gl.STREAM_DRAW);
        gl.bindVertexArray(m.vao);
        gl.drawElementsInstanced(gl.TRIANGLES, m.icount, gl.UNSIGNED_INT, 0, d.inst);
      }

      // Pass 2: Main PBR
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(clearCol[0], clearCol[1], clearCol[2], clearCol[3]);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      gl.useProgram(pbrProg);
      gl.uniformMatrix4fv(loc.vp, false, vp);
      gl.uniformMatrix4fv(loc.lvp, false, lightVP);
      gl.uniform3fv(loc.cam, cam);
      gl.uniform4f(loc.sunD, lf[0], lf[1], lf[2], lf[3]);
      gl.uniform4f(loc.sunC, lf[4], lf[5], lf[6], lf[7]);
      gl.uniform3f(loc.sky, lf[8], lf[9], lf[10]);
      gl.uniform3f(loc.gnd, lf[12], lf[13], lf[14]);
      gl.uniform3f(loc.fog, lf[16], lf[17], lf[18]);
      const pcnt = Math.min(lu[11], 8);
      gl.uniform1i(loc.pcnt, pcnt);
      const pPos = new Float32Array(32), pCol = new Float32Array(32);
      for (let i = 0; i < pcnt; i++) {
        pPos.set(lf.subarray(36 + i * 8, 40 + i * 8), i * 4);
        pCol.set(lf.subarray(40 + i * 8, 44 + i * 8), i * 4);
      }
      gl.uniform4fv(loc.pPos, pPos);
      gl.uniform4fv(loc.pCol, pCol);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, shadowTex);
      gl.uniform1i(loc.shMap, 0);

      for (const d of draws) {
        const m = meshes.get(d.meshId);
        if (!m) continue;
        const mat = mats[d.matId] || mats[0];
        if (mat.flags & 1) gl.disable(gl.CULL_FACE); else gl.enable(gl.CULL_FACE);
        const atid = (mat.flags >>> 12) & 255;
        const ntid = (mat.flags >>> 20) & 255;
        gl.activeTexture(gl.TEXTURE1);
        gl.bindTexture(gl.TEXTURE_2D, (atid > 0 && textures.get(atid)) || defaultWhiteTex);
        gl.uniform1i(loc.albedoTex, 1);
        gl.activeTexture(gl.TEXTURE2);
        gl.bindTexture(gl.TEXTURE_2D, (ntid > 0 && textures.get(ntid)) || defaultNormalTex);
        gl.uniform1i(loc.normalTex, 2);
        const useSkin = ((mat.flags & (1 << 28)) !== 0 && m.hasSkin && d.bones) ? 1 : 0;
        gl.uniform1i(loc.useSkin, useSkin);
        if (useSkin) gl.uniformMatrix4fv(loc.bones, false, d.bones);
        gl.uniform4fv(loc.albedo, mat.albedo);
        gl.uniform3fv(loc.mra, mat.mra);
        gl.uniform1i(loc.mflags, mat.flags);
        gl.uniform4fv(loc.emiss, mat.emiss);
        gl.bindBuffer(gl.ARRAY_BUFFER, m.mbo);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(wasmMod.memory.buffer, d.mptr, d.inst * 16), gl.STREAM_DRAW);
        gl.bindBuffer(gl.ARRAY_BUFFER, m.cbo);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(wasmMod.memory.buffer, d.cptr, d.inst * 4), gl.STREAM_DRAW);
        gl.bindVertexArray(m.vao);
        gl.drawElementsInstanced((d.flags & 2) ? gl.LINES : gl.TRIANGLES, m.icount, gl.UNSIGNED_INT, 0, d.inst);
      }

      if (lineVerts > 0 && linePtr) {
        gl.useProgram(lineProg);
        gl.uniformMatrix4fv(loc.lineVP, false, vp);
        gl.bindVertexArray(lineVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, lineVbo);
        gl.bufferData(gl.ARRAY_BUFFER, new Uint8Array(wasmMod.memory.buffer, linePtr, lineVerts * 16), gl.STREAM_DRAW);
        gl.drawArrays(gl.LINES, 0, lineVerts);
      }
      gl.bindVertexArray(null);
    }

    return { resize, execute };
  }

  root.createArca3DPlayerV2 = createArca3DPlayerV2;
})(typeof window !== 'undefined' ? window : globalThis);
