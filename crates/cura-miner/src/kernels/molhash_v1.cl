// CuraHash (CURA) MolHash-V1 (v0.3.0) — Portable OpenCL 1.2 C99 Kernel (NVIDIA / AMD / Intel)
// Real RCSB PDB crystal pocket docking + 32,768 chemically valid SMILES antibiotic scaffolds.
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

__constant int COS16[16] = {
    1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383, 0, 383, 707, 924
};
__constant int SIN16[16] = {
    0, 383, 707, 924, 1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383
};

__constant uchar SCAF_BASE_ROT[8] = { 1, 3, 2, 2, 2, 2, 2, 3 };
__constant uchar RG_ROT[16]       = { 0, 0, 0, 1, 0, 0, 1, 0, 1, 0, 1, 1, 1, 1, 1, 1 };

// 8 scaffolds * 12 core atoms * 4 ints (x, y, z, kind)
__constant int SCAF_ATOMS[8 * 12 * 4] = {
    // 0: Fluoroquinolone
    -2400,0,0,0, -1200,1200,0,0, 0,1200,0,0, 1200,0,0,0, 0,-1200,0,0, -1200,-1200,0,0,
     2400,1200,0,2, 2400,-1200,0,7, -2400,1200,0,1, -3600,1200,400,0, 0,2400,0,0, 1200,2400,-400,0,
    // 1: Oxazolidinone
    -2200,400,0,2, -1200,0,0,0, -600,1100,200,2, 600,800,0,0, 400,-600,-200,1, 1800,-800,0,0,
     2800,200,0,0, 1800,1200,0,0, -1600,-1200,300,1, -2800,-1800,400,2, 3800,200,0,0, 2800,1600,300,0,
    // 2: DiarylEther_InhA
    -2600,1200,0,3, -2000,0,0,0, -1200,-1200,0,0, 0,-600,0,0, 0,600,0,2, 1200,1000,300,0,
     2400,400,300,0, 2400,-1000,0,0, 1200,-1400,-300,0, -2600,-1400,200,0, 3600,400,400,0, 1200,2200,400,0,
    // 3: Diaminopyrimidine
    -2800,1200,0,1, -1800,600,0,0, -1800,-800,0,1, -2800,-1600,0,1, -600,-1200,0,0, -600,600,0,0,
      600,0,400,0, 1800,600,200,0, 2800,-200,0,0, -600,-2400,200,0, 3400,1000,200,0, 3400,-1200,-200,0,
    // 4: Benzimidazole_Amide
    -2600,800,0,2, -1600,200,0,0, -800,1000,0,1, 400,400,0,0, 1200,1200,0,1, 1200,-800,0,1,
     2400,600,0,0, 2400,-800,0,0, 3400,0,0,0, -2600,-800,300,0, 3600,1200,0,0, 3600,-1200,0,0,
    // 5: Thiazole_Amide
    -2400,1000,0,0, -1200,1000,0,0, -600,-200,0,1, 600,-200,0,0, 600,1000,0,2, 1800,-800,0,0,
     2800,0,0,5, 2600,-1600,0,1, -2400,-600,0,0, -3400,1200,300,0, 3800,-1200,200,0, -3400,-800,-300,0,
    // 6: Indole_Carboxamide
    -2200,1200,0,2, -1600,0,0,0, -2200,-1200,0,1, -400,0,0,0, 400,1000,0,0, 400,-1000,0,1,
     1600,600,0,0, 1600,-600,0,0, 2800,0,0,0, -3400,-1400,300,0, 3200,1200,0,0, 3200,-1200,0,0,
    // 7: Cephalosporin_Core
    -2600,1200,0,2, -1600,600,0,0, -1600,-600,0,1, -400,-600,200,0, -400,600,200,0, 800,1200,0,5,
      800,-1200,-200,7, -2600,-1200,300,1, 1800,0,0,0, 2000,1600,200,0, -3600,-600,400,0, -3600,-2000,-200,0
};

// 16 R-groups * 2 atoms * 4 ints (dx, dy, dz, kind)
__constant int RG_ATOMS[16 * 2 * 4] = {
    1200,0,0,4, 1200,0,0,4,
    1400,0,0,4, 1400,0,0,4,
    1200,0,0,0, 1200,0,0,0,
    1200,0,0,0, 2200,700,0,0,
    1200,0,0,0, 2100,600,600,4,
    1200,0,0,3, 1200,0,0,3,
    1200,0,0,2, 2200,600,0,0,
    1200,0,0,1, 1200,0,0,1,
    1200,0,0,1, 2200,-600,0,0,
    1200,0,0,0, 2300,0,0,1,
    1200,500,0,2, 1200,-700,0,1,
    1200,500,0,2, 1200,-700,0,7,
    1300,500,0,5, 2100,-600,500,1,
    1200,500,0,0, 2100,-500,400,0,
    1200,0,0,1, 2800,400,0,2,
    1200,0,0,1, 2800,400,0,6
};

static inline uint rotr32(uint x, uint n) { return (x >> n) | (x << (32u - n)); }

static inline void b3_g(uint *s, int a, int b, int c, int d, uint mx, uint my) {
    s[a] = s[a] + s[b] + mx; s[d] = rotr32(s[d] ^ s[a], 16u);
    s[c] = s[c] + s[d];      s[b] = rotr32(s[b] ^ s[c], 12u);
    s[a] = s[a] + s[b] + my; s[d] = rotr32(s[d] ^ s[a], 8u);
    s[c] = s[c] + s[d];      s[b] = rotr32(s[b] ^ s[c], 7u);
}

static inline void b3_round(uint *s, const uint *m) {
    b3_g(s,0,4, 8,12,m[0],m[1]);   b3_g(s,1,5, 9,13,m[2],m[3]);
    b3_g(s,2,6,10,14,m[4],m[5]);   b3_g(s,3,7,11,15,m[6],m[7]);
    b3_g(s,0,5,10,15,m[8],m[9]);   b3_g(s,1,6,11,12,m[10],m[11]);
    b3_g(s,2,7, 8,13,m[12],m[13]); b3_g(s,3,4, 9,14,m[14],m[15]);
}

static void b3_compress(const uint cv[8], const uint bw[16], ulong counter, uint blen, uint flags, uint out16[16]) {
    uint s[16], m[16], nm[16];
    for (int i = 0; i < 8; i++) s[i] = cv[i];
    s[8]=B3_IV[0]; s[9]=B3_IV[1]; s[10]=B3_IV[2]; s[11]=B3_IV[3];
    s[12]=(uint)(counter & 0xFFFFFFFFul); s[13]=(uint)(counter >> 32); s[14]=blen; s[15]=flags;
    for (int i = 0; i < 16; i++) m[i] = bw[i];
    for (int r = 0; r < 7; r++) {
        b3_round(s, m);
        if (r < 6) {
            for (int i = 0; i < 16; i++) nm[i] = m[B3_PERM[i]];
            for (int i = 0; i < 16; i++) m[i] = nm[i];
        }
    }
    for (int i = 0; i < 8; i++) { out16[i] = s[i] ^ s[i+8]; out16[i+8] = s[i+8] ^ cv[i]; }
}

static inline uint load_le32(const uchar *p) {
    return ((uint)p[0]) | (((uint)p[1])<<8) | (((uint)p[2])<<16) | (((uint)p[3])<<24);
}
static inline void store_le32(uchar *p, uint v) {
    p[0]=(uchar)(v&0xFFu); p[1]=(uchar)((v>>8)&0xFFu); p[2]=(uchar)((v>>16)&0xFFu); p[3]=(uchar)((v>>24)&0xFFu);
}
static inline void store_le64(uchar *p, ulong v) {
    for (int i = 0; i < 8; i++) p[i] = (uchar)((v >> (8*i)) & 0xFFul);
}

static void blake3_hash32(const uchar *input, uint input_len, uchar out32[32]) {
    uint cv[8];
    for (int i = 0; i < 8; i++) cv[i] = B3_IV[i];
    uint n_blocks = (input_len == 0u) ? 1u : ((input_len + 63u) / 64u);
    for (uint b = 0u; b < n_blocks; b++) {
        uchar blk[64];
        for (int i = 0; i < 64; i++) blk[i] = 0;
        uint off = b * 64u;
        uint take = (off < input_len) ? ((input_len - off < 64u) ? (input_len - off) : 64u) : 0u;
        for (uint i = 0u; i < take; i++) blk[i] = input[off + i];
        uint words[16];
        for (int i = 0; i < 16; i++) words[i] = load_le32(&blk[i*4]);
        uint flags = (b == 0u ? CHUNK_START : 0u) | (b + 1u == n_blocks ? (CHUNK_END | ROOT) : 0u);
        uint out16[16];
        b3_compress(cv, words, 0ul, take, flags, out16);
        if (b + 1u == n_blocks) {
            for (int i = 0; i < 8; i++) store_le32(&out32[i*4], out16[i]);
        } else {
            for (int i = 0; i < 8; i++) cv[i] = out16[i];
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
    return 1000000L / (denom < 1L ? 1L : denom);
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
static inline int is_hydrophobic(uchar k)    { return (k == 0 || k == 4 || k == 5); }
static inline int is_hbond_donor(uchar k)    { return (k == 1 || k == 3 || k == 6); }
static inline int is_hbond_acceptor(uchar k) { return (k == 2 || k == 3 || k == 7); }
static inline int atom_charge(uchar k)       { return (k == 6) ? 1 : ((k == 7) ? -1 : 0); }

static inline void rigid_pose(int x, int y, int z, int ax, int ay, int az, int tx, int ty, int tz, int *ox, int *oy, int *oz) {
    int cx = COS16[ax], sx = SIN16[ax];
    int cy = COS16[ay], sy = SIN16[ay];
    int cz = COS16[az], sz = SIN16[az];
    int y1 = (y * cx - z * sx) / 1000;
    int z1 = (y * sx + z * cx) / 1000;
    int x2 = (x * cy + z1 * sy) / 1000;
    int z2 = (-x * sy + z1 * cy) / 1000;
    *ox = (x2 * cz - y1 * sz) / 1000 + tx;
    *oy = (x2 * sz + y1 * cz) / 1000 + ty;
    *oz = z2 + tz;
}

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
    __constant const int *pocket_xyzk,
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

    // 1. Seed = BLAKE3("CURAHASH_DOCK_V2" || prefix || target_id || nonce_le)
    uchar dock_in[320];
    const uchar tag1[16] = {'C','U','R','A','H','A','S','H','_','D','O','C','K','_','V','2'};
    uint pos = 0u;
    for (uint i = 0u; i < 16u; i++) dock_in[pos++] = tag1[i];
    for (uint i = 0u; i < prefix_len + tid_len; i++) dock_in[pos++] = prefix_and_tid[i];
    store_le64(&dock_in[pos], nonce);
    pos += 8u;

    uchar seed[32];
    blake3_hash32(dock_in, pos, seed);

    int scaf_idx = (int)(seed[0] & 7u);
    int r1 = (int)(seed[1] & 15u);
    int r2 = (int)(seed[2] & 15u);
    int r3 = (int)(seed[3] & 15u);
    int ax = (int)(seed[4] & 15u);
    int ay = (int)(seed[5] & 15u);
    int az = (int)(seed[6] & 15u);
    int tx = ((int)seed[7] * 20) - 2550;
    int ty = ((int)seed[8] * 20) - 2550;
    int tz = ((int)seed[9] * 20) - 2550;

    // 2. Assemble 18-atom rigid 3D pose of real SMILES antibiotic molecule
    int lx[18], ly[18], lz[18];
    uchar lk[18];
    int sbase = scaf_idx * 48;
    for (int i = 0; i < 12; i++) {
        int x = SCAF_ATOMS[sbase + i*4 + 0];
        int y = SCAF_ATOMS[sbase + i*4 + 1];
        int z = SCAF_ATOMS[sbase + i*4 + 2];
        lk[i] = (uchar)SCAF_ATOMS[sbase + i*4 + 3];
        rigid_pose(x, y, z, ax, ay, az, tx, ty, tz, &lx[i], &ly[i], &lz[i]);
    }
    int rs[3] = { r1, r2, r3 };
    for (int g = 0; g < 3; g++) {
        int ax0 = SCAF_ATOMS[sbase + (9+g)*4 + 0];
        int ay0 = SCAF_ATOMS[sbase + (9+g)*4 + 1];
        int az0 = SCAF_ATOMS[sbase + (9+g)*4 + 2];
        int dir_x = (ax0 >= 0) ? 1 : -1;
        int dir_y = (ay0 >= 0) ? 1 : -1;
        int rbase = rs[g] * 8;
        for (int j = 0; j < 2; j++) {
            int dx = RG_ATOMS[rbase + j*4 + 0];
            int dy = RG_ATOMS[rbase + j*4 + 1];
            int dz = RG_ATOMS[rbase + j*4 + 2];
            int idx = 12 + g*2 + j;
            lk[idx] = (uchar)RG_ATOMS[rbase + j*4 + 3];
            rigid_pose(ax0 + dir_x*dx, ay0 + dir_y*dy, az0 + dz, ax, ay, az, tx, ty, tz, &lx[idx], &ly[idx], &lz[idx]);
        }
    }

    // 3. Score against real 64-atom RCSB PDB binding pocket
    long raw_energy = 0L;
    for (int li = 0; li < 18; li++) {
        int lax = lx[li], lay = ly[li], laz = lz[li];
        uchar lak = lk[li];
        int lr = vdw_radius_ma(lak);
        int l_hyd = is_hydrophobic(lak);
        int l_don = is_hbond_donor(lak);
        int l_acc = is_hbond_acceptor(lak);
        int l_chg = atom_charge(lak);

        for (int pi = 0; pi < 64; pi++) {
            long dx = (long)(lax - pocket_xyzk[pi*4 + 0]);
            long dy = (long)(lay - pocket_xyzk[pi*4 + 1]);
            long dz = (long)(laz - pocket_xyzk[pi*4 + 2]);
            ulong d2 = (ulong)(dx*dx + dy*dy + dz*dz);
            if (d2 > 64000000ul) continue;

            uchar pak = (uchar)pocket_xyzk[pi*4 + 3];
            long dist = (long)isqrt_u64(d2);
            long opt = (long)(lr + vdw_radius_ma(pak));
            long d = dist - opt;

            raw_energy -= (36L * exp_neg_fixed((d * d) / 250L)) / 1000L;
            long dm3 = d - 3000L;
            raw_energy -= (5L * exp_neg_fixed((dm3 * dm3) / 4000L)) / 1000L;
            if (d < 0L) raw_energy += (840L * d * d) / 1000000L;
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

    int rot_bonds = (int)SCAF_BASE_ROT[scaf_idx] + (int)RG_ROT[r1] + (int)RG_ROT[r2] + (int)RG_ROT[r3];
    long entropy_denom = 1000L + (long)rot_bonds * 58L;
    long final_mkcal = (raw_energy * 2500L) / entropy_denom;
    if (final_mkcal < -25000L) final_mkcal = -25000L;
    if (final_mkcal >  50000L) final_mkcal =  50000L;
    int affinity = (int)final_mkcal;

    if (affinity > min_affinity_mkcal) return;

    // 4. Ligand commitment & PoUW proof_hash
    uchar lh_in[64];
    const uchar tag2[23] = {'C','U','R','A','H','A','S','H','_','S','M','I','L','E','S','_','P','O','S','E','_','V','2'};
    uint lpos = 0u;
    for (uint i = 0u; i < 23u; i++) lh_in[lpos++] = tag2[i];
    lh_in[lpos++] = (uchar)scaf_idx;
    lh_in[lpos++] = (uchar)r1;
    lh_in[lpos++] = (uchar)r2;
    lh_in[lpos++] = (uchar)r3;
    lh_in[lpos++] = (uchar)ax;
    lh_in[lpos++] = (uchar)ay;
    lh_in[lpos++] = (uchar)az;
    store_le32(&lh_in[lpos], (uint)tx); lpos += 4u;
    store_le32(&lh_in[lpos], (uint)ty); lpos += 4u;
    store_le32(&lh_in[lpos], (uint)tz); lpos += 4u;

    uchar lig_hash[32];
    blake3_hash32(lh_in, lpos, lig_hash);

    uchar proof_in[384];
    const uchar tag3[17] = {'C','U','R','A','H','A','S','H','_','P','R','O','O','F','_','V','1'};
    uint ppos = 0u;
    for (uint i = 0u; i < 17u; i++) proof_in[ppos++] = tag3[i];
    for (uint i = 0u; i < prefix_len + tid_len; i++) proof_in[ppos++] = prefix_and_tid[i];
    store_le64(&proof_in[ppos], nonce); ppos += 8u;
    for (uint i = 0u; i < 32u; i++) proof_in[ppos++] = lig_hash[i];
    store_le32(&proof_in[ppos], (uint)affinity); ppos += 4u;

    uchar proof_hash[32];
    blake3_hash32(proof_in, ppos, proof_hash);

    if (hash_le_target(proof_hash, share_target)) {
        if (atomic_cmpxchg(found_flag, 0u, 1u) == 0u) {
            *out_nonce = nonce;
            *out_affinity = affinity;
            for (int i = 0; i < 32; i++) out_proof_hash[i] = proof_hash[i];
        }
    }
}
