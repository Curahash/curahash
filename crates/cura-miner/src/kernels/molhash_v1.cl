// CuraHash (CURA) MolHash-V1 — Portable OpenCL 1.2 C99 Kernel (NVIDIA / AMD / Intel)
// 100% pure integer (i32/i64/u32/u64) arithmetic — bit-for-bit identical to Rust cura-pouw CPU verifier.

#define CHUNK_START 1u
#define CHUNK_END   2u
#define ROOT        8u

__constant uint B3_IV[8] = {
    0x6A09E667u, 0xBB67AE85u, 0x3C6EF372u, 0xA54FF53Au,
    0x510E527Fu, 0x9B05688Cu, 0x1F83D9ABu, 0x5BE0CD19u
};

__constant uchar B3_PERM[16] = {
    2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8
};

static inline uint rotr32(uint x, uint n) {
    return (x >> n) | (x << (32u - n));
}

static inline void b3_g(uint *s, int a, int b, int c, int d, uint mx, uint my) {
    s[a] = s[a] + s[b] + mx;
    s[d] = rotr32(s[d] ^ s[a], 16u);
    s[c] = s[c] + s[d];
    s[b] = rotr32(s[b] ^ s[c], 12u);
    s[a] = s[a] + s[b] + my;
    s[d] = rotr32(s[d] ^ s[a], 8u);
    s[c] = s[c] + s[d];
    s[b] = rotr32(s[b] ^ s[c], 7u);
}

static inline void b3_round(uint *s, const uint *m) {
    b3_g(s, 0, 4,  8, 12, m[0],  m[1]);
    b3_g(s, 1, 5,  9, 13, m[2],  m[3]);
    b3_g(s, 2, 6, 10, 14, m[4],  m[5]);
    b3_g(s, 3, 7, 11, 15, m[6],  m[7]);
    b3_g(s, 0, 5, 10, 15, m[8],  m[9]);
    b3_g(s, 1, 6, 11, 12, m[10], m[11]);
    b3_g(s, 2, 7,  8, 13, m[12], m[13]);
    b3_g(s, 3, 4,  9, 14, m[14], m[15]);
}

static void b3_compress(
    const uint cv[8],
    const uint block_words[16],
    ulong counter,
    uint block_len,
    uint flags,
    uint out16[16]
) {
    uint s[16];
    for (int i = 0; i < 8; i++) s[i] = cv[i];
    s[8]  = B3_IV[0];
    s[9]  = B3_IV[1];
    s[10] = B3_IV[2];
    s[11] = B3_IV[3];
    s[12] = (uint)(counter & 0xFFFFFFFFul);
    s[13] = (uint)(counter >> 32);
    s[14] = block_len;
    s[15] = flags;

    uint m[16];
    uint next_m[16];
    for (int i = 0; i < 16; i++) m[i] = block_words[i];

    for (int r = 0; r < 7; r++) {
        b3_round(s, m);
        if (r < 6) {
            for (int i = 0; i < 16; i++) next_m[i] = m[B3_PERM[i]];
            for (int i = 0; i < 16; i++) m[i] = next_m[i];
        }
    }

    for (int i = 0; i < 8; i++) {
        out16[i]     = s[i] ^ s[i + 8];
        out16[i + 8] = s[i + 8] ^ cv[i];
    }
}

static inline uint load_le32(const uchar *p) {
    return ((uint)p[0]) | (((uint)p[1]) << 8) | (((uint)p[2]) << 16) | (((uint)p[3]) << 24);
}

static inline void store_le32(uchar *p, uint v) {
    p[0] = (uchar)(v & 0xFFu);
    p[1] = (uchar)((v >> 8) & 0xFFu);
    p[2] = (uchar)((v >> 16) & 0xFFu);
    p[3] = (uchar)((v >> 24) & 0xFFu);
}

static inline void store_le64(uchar *p, ulong v) {
    for (int i = 0; i < 8; i++) p[i] = (uchar)((v >> (8 * i)) & 0xFFul);
}

// Single-chunk BLAKE3 XOF (for input length <= 1024 bytes).
// Produces `out_blocks` * 64 bytes (e.g. out_blocks=1 for 32-byte hash, out_blocks=4 for 256-byte XOF).
static void blake3_single_chunk_xof(
    const uchar *input,
    uint input_len,
    uchar *out,
    uint out_blocks
) {
    uint cv[8];
    for (int i = 0; i < 8; i++) cv[i] = B3_IV[i];

    uint n_blocks = (input_len == 0u) ? 1u : ((input_len + 63u) / 64u);
    uint last_words[16];
    uint last_len = 0u;
    uint last_flags = 0u;

    for (uint b = 0u; b < n_blocks; b++) {
        uchar blk[64];
        for (int i = 0; i < 64; i++) blk[i] = 0;
        uint off = b * 64u;
        uint take = (off < input_len) ? ((input_len - off < 64u) ? (input_len - off) : 64u) : 0u;
        for (uint i = 0u; i < take; i++) blk[i] = input[off + i];

        uint words[16];
        for (int i = 0; i < 16; i++) words[i] = load_le32(&blk[i * 4]);

        uint flags = 0u;
        if (b == 0u) flags |= CHUNK_START;
        if (b + 1u == n_blocks) {
            flags |= CHUNK_END | ROOT;
            for (int i = 0; i < 16; i++) last_words[i] = words[i];
            last_len = take;
            last_flags = flags;
        } else {
            uint tmp[16];
            b3_compress(cv, words, 0ul, take, flags, tmp);
            for (int i = 0; i < 8; i++) cv[i] = tmp[i];
        }
    }

    for (uint ob = 0u; ob < out_blocks; ob++) {
        uint out16[16];
        b3_compress(cv, last_words, (ulong)ob, last_len, last_flags, out16);
        for (int i = 0; i < 16; i++) {
            store_le32(&out[ob * 64u + (uint)(i * 4)], out16[i]);
        }
    }
}

static inline ulong isqrt_u64(ulong n) {
    if (n < 2ul) return n;
    int lz = clz(n);
    uint shift = (uint)((64 - lz + 1) / 2);
    ulong x = (shift >= 64u) ? (1ul << 63) : (1ul << shift);
    for (int iter = 0; iter < 64; iter++) {
        ulong y = (x + n / x) >> 1;
        if (y >= x) return x;
        x = y;
    }
    return x;
}

static inline long exp_neg_fixed(long u) {
    if (u <= 0L) return 1000L;
    if (u >= 6000L) return 0L;
    long denom = 1000L + u + (u * u) / 2000L;
    if (denom < 1L) denom = 1L;
    return 1000000L / denom;
}

static inline int vdw_radius_ma(uchar k) {
    switch (k) {
        case 0: return 1700;
        case 1: case 6: return 1550;
        case 2: case 3: case 7: return 1520;
        case 4: return 1470;
        default: return 1800;
    }
}

static inline int is_hydrophobic(uchar k) { return (k == 0 || k == 4 || k == 5); }
static inline int is_hbond_donor(uchar k) { return (k == 1 || k == 3 || k == 6); }
static inline int is_hbond_acceptor(uchar k) { return (k == 2 || k == 3 || k == 7); }
static inline int atom_charge(uchar k) { return (k == 6) ? 1 : ((k == 7) ? -1 : 0); }

static inline int hash_le_target(const uchar h[32], __constant const uchar *tgt) {
    for (int i = 0; i < 32; i++) {
        if (h[i] < tgt[i]) return 1;
        if (h[i] > tgt[i]) return 0;
    }
    return 1;
}

__kernel void molhash_v1_search(
    __constant const uchar *prefix_and_tid,
    const uint prefix_len,
    const uint tid_len,
    __constant const int *pocket_xyzk, // 64 * 4 ints (x, y, z, kind)
    __constant const uchar *share_target,
    const int min_affinity_mkcal,
    const ulong start_nonce,
    const uint count,
    __global volatile uint *found_flag,
    __global ulong *out_nonce,
    __global int *out_affinity,
    __global uchar *out_proof_hash
) {
    uint gid = get_global_id(0);
    if (gid >= count) return;
    if (*found_flag != 0u) return;

    ulong nonce = start_nonce + (ulong)gid;

    // 1. Build ligand XOF input: "CURAHASH_LIGAND_V1" (18) + prefix + target_id + nonce_le(8)
    uchar lig_in[320];
    const uchar tag1[18] = {'C','U','R','A','H','A','S','H','_','L','I','G','A','N','D','_','V','1'};
    uint pos = 0u;
    for (uint i = 0u; i < 18u; i++) lig_in[pos++] = tag1[i];
    for (uint i = 0u; i < prefix_len + tid_len; i++) lig_in[pos++] = prefix_and_tid[i];
    store_le64(&lig_in[pos], nonce);
    pos += 8u;

    uchar xof[256];
    blake3_single_chunk_xof(lig_in, pos, xof, 4u);

    uint n_atoms = 14u + ((uint)xof[0] % 12u);
    uchar rot_bonds = (uchar)(1u + ((uint)xof[1] % 7u));
    int cx = ((int)xof[2] * 20) - 2550;
    int cy = ((int)xof[3] * 20) - 2550;
    int cz = ((int)xof[4] * 20) - 2550;

    int lx[25], ly[25], lz[25];
    uchar lk[25];

    uchar enc_in[384];
    const uchar tag2[18] = {'C','U','R','A','H','A','S','H','_','L','I','G','E','N','C','_','V','1'};
    uint epos = 0u;
    for (uint i = 0u; i < 18u; i++) enc_in[epos++] = tag2[i];

    for (uint i = 0u; i < n_atoms; i++) {
        uint boff = 8u + i * 8u;
        uchar b0 = xof[boff + 0u];
        uchar b1 = xof[boff + 1u];
        uchar b2 = xof[boff + 2u];
        uchar b3 = xof[boff + 3u];
        uchar b4 = xof[boff + 4u];
        if (i > 0u) {
            cx = clamp(cx + (((int)b0 - 128) * 12), -6500, 6500);
            cy = clamp(cy + (((int)b1 - 128) * 12), -6500, 6500);
            cz = clamp(cz + (((int)b2 - 128) * 12), -6500, 6500);
        }
        uchar r = b3 % 20u;
        uchar kind;
        if (r <= 10u) kind = 0;
        else if (r <= 12u) kind = 1;
        else if (r <= 14u) kind = 2;
        else if (r <= 16u) kind = 3;
        else if (r == 17u) kind = 4;
        else if (r == 18u) kind = 5;
        else kind = ((b4 & 1u) == 0u) ? 6 : 7;

        lx[i] = cx; ly[i] = cy; lz[i] = cz; lk[i] = kind;
        store_le32(&enc_in[epos], (uint)cx); epos += 4u;
        store_le32(&enc_in[epos], (uint)cy); epos += 4u;
        store_le32(&enc_in[epos], (uint)cz); epos += 4u;
        enc_in[epos++] = kind;
    }

    // 2. Score Vina-inspired binding affinity (exact fixed-point i64)
    long raw_energy = 0L;
    for (uint li = 0u; li < n_atoms; li++) {
        int lax = lx[li], lay = ly[li], laz = lz[li];
        uchar lak = lk[li];
        int lr = vdw_radius_ma(lak);
        int l_hyd = is_hydrophobic(lak);
        int l_don = is_hbond_donor(lak);
        int l_acc = is_hbond_acceptor(lak);
        int l_chg = atom_charge(lak);

        for (int pi = 0; pi < 64; pi++) {
            int pax = pocket_xyzk[pi * 4 + 0];
            int pay = pocket_xyzk[pi * 4 + 1];
            int paz = pocket_xyzk[pi * 4 + 2];
            uchar pak = (uchar)pocket_xyzk[pi * 4 + 3];

            long dx = (long)(lax - pax);
            long dy = (long)(lay - pay);
            long dz = (long)(laz - paz);
            ulong d2 = (ulong)(dx * dx + dy * dy + dz * dz);
            if (d2 > 64000000ul) continue;

            long dist = (long)isqrt_u64(d2);
            long opt = (long)(lr + vdw_radius_ma(pak));
            long d = dist - opt;

            long g1_arg = (d * d) / 250L;
            raw_energy -= (36L * exp_neg_fixed(g1_arg)) / 1000L;

            long dm3 = d - 3000L;
            long g2_arg = (dm3 * dm3) / 4000L;
            raw_energy -= (5L * exp_neg_fixed(g2_arg)) / 1000L;

            if (d < 0L) {
                raw_energy += (840L * d * d) / 1000000L;
            }
            if (l_hyd && is_hydrophobic(pak) && d < 1500L) {
                long ramp = (d <= 500L) ? 1000L : (1500L - d);
                raw_energy -= (35L * ramp) / 1000L;
            }
            if (((l_don && is_hbond_acceptor(pak)) || (l_acc && is_hbond_donor(pak))) && d < 200L) {
                long ramp = (d <= -700L) ? 1000L : (((200L - d) * 1000L) / 900L);
                raw_energy -= (587L * ramp) / 1000L;
            }
            long q = (long)(l_chg * atom_charge(pak));
            if (q != 0L) {
                long denom = ((dist > 2000L) ? dist : 2000L) / 100L;
                raw_energy += (q * 4500L) / denom;
            }
        }
    }

    long entropy_denom = 1000L + (long)rot_bonds * 58L;
    long final_mkcal = (raw_energy * 5000L) / entropy_denom;
    if (final_mkcal < -25000L) final_mkcal = -25000L;
    if (final_mkcal >  50000L) final_mkcal =  50000L;
    int affinity = (int)final_mkcal;

    if (affinity > min_affinity_mkcal) return;

    // 3. Compute ligand_hash & proof_hash only for strong-binding candidates!
    uchar lig_hash_blk[64];
    blake3_single_chunk_xof(enc_in, epos, lig_hash_blk, 1u);

    uchar proof_in[384];
    const uchar tag3[17] = {'C','U','R','A','H','A','S','H','_','P','R','O','O','F','_','V','1'};
    uint ppos = 0u;
    for (uint i = 0u; i < 17u; i++) proof_in[ppos++] = tag3[i];
    for (uint i = 0u; i < prefix_len + tid_len; i++) proof_in[ppos++] = prefix_and_tid[i];
    store_le64(&proof_in[ppos], nonce); ppos += 8u;
    for (uint i = 0u; i < 32u; i++) proof_in[ppos++] = lig_hash_blk[i];
    store_le32(&proof_in[ppos], (uint)affinity); ppos += 4u;

    uchar proof_blk[64];
    blake3_single_chunk_xof(proof_in, ppos, proof_blk, 1u);

    if (hash_le_target(proof_blk, share_target)) {
        if (atomic_cmpxchg(found_flag, 0u, 1u) == 0u) {
            *out_nonce = nonce;
            *out_affinity = affinity;
            for (int i = 0; i < 32; i++) out_proof_hash[i] = proof_blk[i];
        }
    }
}
