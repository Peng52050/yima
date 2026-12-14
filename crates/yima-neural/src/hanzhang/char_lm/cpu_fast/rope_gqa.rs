#![allow(dead_code)]
//! `yima-micro-24m-q8.ymm`（`ModelArch::MicroQwen`）现代 Transformer 算子：
//! - **RMSNorm**：省去均值计算与 beta 偏置，稳定且更快；
//! - **RoPE（旋转位置编码）**：相对位置感知，无需固定绝对位置嵌入表；
//! - **SwiGLU**：`SiLU(gate) * up` 门控激活；
//! - **GQA（Grouped-Query Attention）**：`n_head` 个 Q 头共享 `n_kv_head` 个 KV 头，配合 LCP 前缀 KV-Cache 显著降低内存带宽。

use super::ops::{axpy_f32, dot_f32};

/// RMSNorm：`out[i] = x[i] / sqrt(mean(x^2) + eps) * weight[i]`。
pub fn rms_norm_rows(x: &[f32], m: usize, c: usize, weight: &[f32], eps: f32, out: &mut [f32]) {
    let inv_c = 1.0 / c as f32;
    for row in 0..m {
        let src = &x[row * c..(row + 1) * c];
        let dst = &mut out[row * c..(row + 1) * c];
        let mut sq_sum = 0.0f32;
        for &v in src {
            sq_sum += v * v;
        }
        let inv_rms = 1.0 / (sq_sum * inv_c + eps).sqrt();
        for i in 0..c {
            dst[i] = src[i] * inv_rms * weight[i];
        }
    }
}

/// 原地应用 RoPE（NeoX half-split 布局：`(x[i], x[i + half])` 旋转 `pos * theta^(-2i/d)`）。
#[inline]
pub fn apply_rope_inplace(vec: &mut [f32], pos: usize, theta: f32) {
    let d = vec.len();
    let half = d / 2;
    let pos_f = pos as f32;
    for i in 0..half {
        let freq = theta.powf(-2.0 * (i as f32) / (d as f32));
        let angle = pos_f * freq;
        let (sin, cos) = angle.sin_cos();
        let x0 = vec[i];
        let x1 = vec[i + half];
        vec[i] = x0 * cos - x1 * sin;
        vec[i + half] = x0 * sin + x1 * cos;
    }
}

/// SwiGLU 门控激活：`out[i] = silu(gate[i]) * up[i]`，其中 `silu(x) = x / (1 + exp(-x))`。
#[inline]
pub fn swiglu_into(gate: &[f32], up: &[f32], out: &mut [f32]) {
    for ((&g, &u), o) in gate.iter().zip(up).zip(out.iter_mut()) {
        let silu = g / (1.0 + (-g).exp());
        *o = silu * u;
    }
}

/// 增量 Prefill 的 Grouped-Query Attention（含 RoPE 与 LCP 前缀 KV-Cache 复用）。
///
/// - `q`: `[new_t, n_head * d]`（将在原地施加 RoPE）；
/// - `k`, `v`: `[new_t, n_kv_head * d]`（`k` 将在原地施加 RoPE 后写入 `prefix_k`）；
/// - `prefix_k`, `prefix_v`: `[n_kv_head, max_prefix, d]`。
#[allow(clippy::too_many_arguments)]
pub fn gqa_prefill_attention_incremental(
    q: &mut [f32],
    k: &mut [f32],
    v: &[f32],
    lcp: usize,
    new_t: usize,
    max_prefix: usize,
    n_head: usize,
    n_kv_head: usize,
    d: usize,
    rope_theta: f32,
    prefix_k: &mut [f32],
    prefix_v: &mut [f32],
    out: &mut [f32],
) {
    let q_stride = n_head * d;
    let kv_stride = n_kv_head * d;
    let head_stride = max_prefix * d;
    let group_size = n_head / n_kv_head;
    let scale = 1.0 / (d as f32).sqrt();

    // 1. 对新增段 Q/K 施加 RoPE 并写入 KV 缓存
    for ti in 0..new_t {
        let pos = lcp + ti;
        for hi in 0..n_head {
            let off = ti * q_stride + hi * d;
            apply_rope_inplace(&mut q[off..off + d], pos, rope_theta);
        }
        for kvh in 0..n_kv_head {
            let src_off = ti * kv_stride + kvh * d;
            apply_rope_inplace(&mut k[src_off..src_off + d], pos, rope_theta);
            let dst_off = kvh * head_stride + pos * d;
            prefix_k[dst_off..dst_off + d].copy_from_slice(&k[src_off..src_off + d]);
            prefix_v[dst_off..dst_off + d].copy_from_slice(&v[src_off..src_off + d]);
        }
    }

    // 2. 分组查询因果自注意力
    let total_t = lcp + new_t;
    let mut scores = vec![0.0f32; total_t];
    for hi in 0..n_head {
        let kvh = hi / group_size;
        let k_head = &prefix_k[kvh * head_stride..(kvh + 1) * head_stride];
        let v_head = &prefix_v[kvh * head_stride..(kvh + 1) * head_stride];
        for qi in 0..new_t {
            let pos = lcp + qi;
            let q_vec = &q[qi * q_stride + hi * d..qi * q_stride + (hi + 1) * d];
            let mut max_s = f32::NEG_INFINITY;
            for kj in 0..=pos {
                let s = dot_f32(q_vec, &k_head[kj * d..(kj + 1) * d]) * scale;
                scores[kj] = s;
                if s > max_s {
                    max_s = s;
                }
            }
            let mut sum = 0.0f32;
            for s in &mut scores[..=pos] {
                let e = (*s - max_s).exp();
                *s = e;
                sum += e;
            }
            let inv_sum = 1.0 / sum;
            let dst = &mut out[qi * q_stride + hi * d..qi * q_stride + (hi + 1) * d];
            dst.fill(0.0);
            for (kj, &w) in scores[..=pos].iter().enumerate() {
                axpy_f32(dst, &v_head[kj * d..(kj + 1) * d], w * inv_sum);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_preserves_norm_and_relative_dot_product() {
        let mut q0 = vec![1.0, -0.5, 0.25, 0.75];
        let mut k0 = vec![0.5, 0.5, -0.25, 1.0];
        let orig_norm: f32 = q0.iter().map(|v| v * v).sum();

        // 位置 (3, 5) 与位置 (10, 12) 相对距离均为 2，点积必须严格一致
        let mut q_a = q0.clone();
        let mut k_a = k0.clone();
        apply_rope_inplace(&mut q_a, 3, 10_000.0);
        apply_rope_inplace(&mut k_a, 5, 10_000.0);
        let rot_norm: f32 = q_a.iter().map(|v| v * v).sum();
        assert!((orig_norm - rot_norm).abs() < 1e-5);

        apply_rope_inplace(&mut q0, 10, 10_000.0);
        apply_rope_inplace(&mut k0, 12, 10_000.0);
        assert!((dot_f32(&q_a, &k_a) - dot_f32(&q0, &k0)).abs() < 1e-5);
    }

    #[test]
    fn rms_norm_swiglu_and_gqa_prefill_produce_finite_outputs() {
        let x = [1.0f32, 2.0, 3.0, 4.0];
        let w = [1.0f32; 4];
        let mut normed = [0.0f32; 4];
        rms_norm_rows(&x, 1, 4, &w, 1e-6, &mut normed);
        let rms = (30.0f32 / 4.0 + 1e-6).sqrt();
        assert!((normed[0] - 1.0 / rms).abs() < 1e-5);

        let mut act = [0.0f32; 4];
        swiglu_into(&[0.0, 1.0, -1.0, 2.0], &[1.0, 2.0, 3.0, 4.0], &mut act);
        assert!((act[0] - 0.0).abs() < 1e-6);
        assert!(act[1] > 1.4 && act[3] > 6.5);

        // 4 个 Q 头共享 2 个 KV 头（GQA 2:1），增量 prefill 2 个 token
        let (n_head, n_kv_head, d, max_prefix) = (4, 2, 4, 8);
        let mut q = vec![0.25f32; 2 * n_head * d];
        let mut k = vec![0.5f32; 2 * n_kv_head * d];
        let v = vec![1.0f32; 2 * n_kv_head * d];
        let mut pk = vec![0.0f32; n_kv_head * max_prefix * d];
        let mut pv = vec![0.0f32; n_kv_head * max_prefix * d];
        let mut out = vec![0.0f32; 2 * n_head * d];
        gqa_prefill_attention_incremental(
            &mut q, &mut k, &v, 0, 2, max_prefix, n_head, n_kv_head, d, 10_000.0, &mut pk, &mut pv,
            &mut out,
        );
        // V 全为 1.0，softmax 加权后输出应全部精确为 1.0
        assert!(out.iter().all(|&val| (val - 1.0).abs() < 1e-5));
    }
}
