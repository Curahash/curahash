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

__constant uchar SCAF_BASE_ROT[32] = { 1, 3, 2, 2, 1, 2, 1, 3, 3, 1, 1, 1, 1, 1, 2, 2, 2, 1, 3, 1, 1, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 2 };
__constant uchar RG_ROT[32]       = { 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 };

// 8 scaffolds * 12 core atoms * 4 ints (x, y, z, kind)
__constant int SCAF_ATOMS[32 * 12 * 4] = {
    -4368, 243, -164, 2, -3401, -534, -188, 0, -3529, -1920, -309, 2, -1743, 1322, 37, 0, -467, 1759, 127, 1, 577, 880, 98, 0, 1876, 1373, 194, 0, 2904, 447, 160, 0, 2693, -910, 37, 0, 3788, -1909, 0, 0, 365, -481, -25, 0, -949, -892, -115, 0, 212, -2032, -2003, 2, 703, -1845, -849, 0, 1610, -2411, 1123, 0, 913, -1081, 1286, 0, 2779, 210, 339, 1, 3768, 1257, 346, 0, 4665, 1356, -842, 0, -1009, -59, -135, 0, -894, 1230, -612, 0, -3311, 1430, -455, 0, -4578, 2187, -609, 0, -4741, -479, 370, 0, 2070, -2649, -745, 2, 2230, -1335, -312, 0, 3515, -924, -53, 0, 5145, 860, 677, 0, 2687, 1223, 545, 0, 1140, -480, -150, 0, -103, -998, -438, 2, -1314, -373, -337, 0, -3307, 404, -1491, 0, -3833, 891, -312, 0, -3106, 749, 849, 0, -1859, 121, 830, 0, 1044, -1785, -2100, 1, 1717, -873, -1269, 0, 3692, -481, -18, 0, 4974, -875, 459, 1, 1992, 1135, -87, 0, 1587, 2497, 400, 0, -129, 805, -1380, 0, -1278, 315, -595, 0, -2820, 618, 1260, 0, -3262, 1448, 2413, 0, -4630, -997, 1786, 0, -3043, -1282, -100, 0, 3355, 1416, 224, 2, 3796, 234, 21, 0, 5291, 91, -11, 0, 2926, -861, -161, 1, 960, 561, 90, 1, -396, 429, 75, 0, -1438, 1321, 232, 0, -2742, 877, 163, 0, -2996, -462, -64, 0, -4388, -977, -144, 0, -1957, -1363, -222, 0, -643, -927, -154, 0, 864, 87, -1322, 2, 1015, -30, -84, 0, -41, 40, 861, 1, -2202, -788, 24, 0, -3483, -499, -451, 0, -3914, 806, -579, 0, -5240, 1182, -1068, 0, -3044, 1843, -223, 0, 2398, -257, 393, 0, 2679, -399, 1723, 0, 4617, -536, 97, 0, 5874, -643, -731, 0, 3424, 1683, -80, 2, 2967, 491, -149, 0, 3936, -560, -299, 1, 5332, -157, -355, 0, 609, 1254, 65, 0, -617, 622, 91, 0, -1876, 1209, 220, 0, -2988, 362, 222, 0, -2840, -1018, 97, 0, -4045, -1901, 101, 0, -1557, -1561, -30, 0, -449, -742, -33, 0, -1544, -1888, -1384, 2, -2682, -73, -111, 1, -4717, 160, -1465, 0, -6061, 482, -1658, 2, -6121, 1110, 827, 0, -2314, 587, 2379, 4, -689, -388, 422, 0, 1766, -508, 517, 0, 3112, -165, 93, 0, 5497, -436, 365, 0, 5723, 449, -670, 0, 4674, 1027, -1324, 0, 5145, 1738, -675, 1, 4469, 210, -1128, 4, 5369, -828, -474, 2, 1716, 380, -1161, 0, 460, 177, -591, 0, -955, -632, 1262, 1, -2935, 645, 1303, 1, -4110, 1094, 868, 0, -4614, 610, -324, 0, -4363, -857, -2272, 0, -2642, -748, -495, 1, 1433, -1437, 2665, 0, -563, -2826, 165, 0, -1834, -2309, -54, 0, -2020, -950, -197, 0, -3404, -438, -431, 0, -926, -100, -119, 0, -1094, 1225, -256, 1, -294, 3500, -341, 0, 1229, 1566, 35, 1, 1463, 230, 182, 0, 2780, -216, 401, 1, 3824, 797, 458, 0, 356, -583, 99, 0, 4991, 149, 195, 1, 3750, -515, -85, 0, 2488, -2292, -802, 0, 1322, -1667, -577, 1, 2568, 149, 154, 0, 2322, 1418, 647, 0, 304, 2829, 1165, 0, -1043, 175, 104, 0, -2000, 1129, -148, 0, -4334, 1915, -552, 0, -3787, -494, -151, 0, -2838, -1462, 103, 0, 1928, 533, 1752, 0, 3152, 636, 1124, 0, 3281, 472, -241, 0, 4549, 568, -972, 0, 924, 90, -383, 1, -333, -165, -844, 0, -621, -401, -2260, 0, -1208, -157, 213, 0, -3176, -298, 1424, 2, -3490, -643, -805, 1, -4892, -827, -572, 0, -449, 105, 1294, 1, -3578, 1175, 867, 2, -2986, 214, 267, 0, -3825, -803, -299, 1, -5283, -702, -171, 0, -647, 1076, 671, 1, 597, 663, 366, 0, 1862, 1194, 624, 0, 2967, 506, 163, 0, 2848, -685, -541, 0, 4072, -1401, -1025, 0, 1588, -1196, -786, 0, 451, -520, -331, 0, 3363, 1471, 1064, 2, 3084, 665, 138, 0, 4056, 118, -745, 1, 5442, 470, -619, 0, 676, 635, 630, 1, -530, 226, 393, 0, -1716, 577, 1084, 0, -2916, 40, 689, 0, -3068, -841, -357, 0, -4358, -1422, -786, 0, -1911, -1187, -1036, 0, -711, -650, -641, 0, 389, -523, -1669, 2, 948, -181, -595, 0, 222, -41, 613, 1, -2009, 779, 320, 0, -3381, 634, 279, 0, -3906, -619, 521, 0, -5386, -744, 470, 0, -3067, -1680, 793, 0, 2395, 89, -554, 0, 3154, 467, 516, 0, 5687, 972, 730, 0, 4402, 296, -1248, 2, -1114, 1945, -478, 2, -1905, 992, -253, 0, -3307, 1232, -359, 1, -1468, -349, 110, 0, -2343, -1403, 358, 0, -2120, -3859, 1005, 0, -313, -2102, 603, 1, -235, -814, 269, 1, 1350, 994, 825, 0, 2597, 1565, 585, 0, 4817, 1637, -593, 0, 3122, -94, -1027, 0, 763, 1563, 288, 2, 1056, 361, 101, 0, 113, -670, -106, 1, -1976, 653, 31, 0, -3375, 718, -13, 0, -4095, -414, -228, 0, -5579, -341, -274, 0, -3434, -1596, -397, 0, 2476, 20, 100, 0, 3468, 914, 286, 1, 5901, 916, 381, 0, 4383, -1045, -2, 1, -4092, 488, -408, 2, -3009, 1145, -319, 0, -3009, 2536, -354, 2, -1867, -1008, -156, 0, -774, -1801, -31, 1, 441, -1218, 73, 0, 1490, -2059, 195, 1, 2718, -1526, 301, 0, 4315, 315, 410, 0, 1877, 734, 164, 0, 606, 157, 55, 0, -534, 927, -74, 0, 4149, 559, 1307, 2, 3960, -332, 439, 0, 6156, -1376, 905, 0, 2681, -300, -318, 0, 717, -792, -1938, 4, 659, 576, -819, 0, -1697, 1100, -275, 0, -1967, -241, -6, 0, -3517, -2066, 673, 0, -4231, 330, 507, 0, -4001, 1671, 249, 0, -2711, 2021, -144, 0, 3593, 1060, -694, 2, 2919, 151, -135, 0, 3503, -947, 518, 1, 1466, 286, -195, 0, 878, 1376, -844, 0, -495, 1522, -911, 0, -1309, 574, -326, 0, -2679, 704, -384, 0, -3522, -225, 189, 0, -3752, -2345, 1472, 0, -1549, -1450, 898, 0, -712, -510, 318, 0, 1937, -627, -2277, 2, 1154, -370, -1342, 0, -139, -360, -1657, 2, -2393, -99, -1115, 0, -3364, 178, -146, 0, -2992, 448, 1173, 0, -4025, 744, 2214, 0, -1644, 445, 1539, 0, 641, 157, 884, 0, 1611, -117, -73, 0, 3214, 150, 1575, 2, 4115, -358, -452, 1, 1016, 2683, -278, 2, 1234, 1443, -186, 0, 2475, 888, -206, 0, 2576, -491, -96, 0, 3898, -1168, -110, 0, 1502, -1252, 25, 2, -804, -1581, 175, 0, -2066, -1008, 194, 0, -3226, -1932, 333, 0, -2235, 349, 90, 0, -3605, 975, 111, 0, -1150, 1198, -39, 0, 1929, -2430, -19, 1, 1456, -1088, -27, 0, 2331, -42, -72, 1, 1909, 1243, -80, 0, 2915, 2344, -130, 0, 579, 1535, -44, 1, -340, 526, 2, 0, 91, -789, 10, 0, -1014, -1553, 58, 1, -2116, -779, 79, 0, -3552, -1198, 131, 0, -1679, 511, 44, 1, 2305, 3211, -90, 1, 1529, 2019, -48, 0, 2200, 850, 135, 1, 1540, -334, 187, 0, 3648, -1677, 531, 0, 171, -312, 48, 0, -524, -1477, 95, 1, -1874, -1447, -43, 0, -2515, -239, -227, 0, -3980, -156, -382, 0, -1810, 927, -273, 1, -482, 891, -137, 0, 1622, -2145, 466, 2, 1989, -924, 388, 0, 3356, -559, 547, 1, 4401, -1534, 804, 0, 1222, 1467, 19, 1, 69, 2094, -215, 1, -95, 3529, -394, 0, -944, 1193, -265, 0, -3088, 137, -463, 0, -2493, -1110, -242, 0, -3329, -2363, -229, 0, -1110, -1180, -34, 0, 3909, 968, -461, 2, 3117, 375, 346, 0, 3598, -208, 1550, 1, 1716, 345, -59, 0, 781, -244, 693, 1, -489, -228, 250, 0, -2814, -821, 554, 0, -3912, -1461, 1345, 0, -3184, -227, -632, 0, -2182, 373, -1383, 0, -877, 361, -934, 0, 54, 944, -1677, 1, 3217, 540, -733, 2, 2316, -74, -43, 0, 2745, -1259, 574, 1, 1026, 546, -6, 0, 1023, 1918, 12, 1, -106, 2599, 34, 1, -2526, 2932, 71, 0, -1398, 675, 23, 0, -2625, 55, 1, 0, -1550, -2030, -78, 0, -1677, -3521, -136, 0, -326, -1408, -56, 0, 419, -1480, 1043, 2, 967, -563, 385, 0, 218, 371, -403, 1, -1993, 944, 481, 0, -3375, 788, 369, 0, -3933, -1, -611, 0, -5402, -192, -761, 0, -3140, -677, -1534, 0, 2416, -399, 389, 0, 3307, -1178, 1070, 1, 4483, 300, 36, 0, 5621, 1107, -484, 0, 680, 1608, -52, 2, 1008, 409, 35, 0, 70, -645, 40, 1, -2039, 638, -153, 0, -3431, 652, -234, 0, -4170, -512, -210, 0, -5645, -543, -293, 0, -3459, -1690, -103, 0, 2453, 110, 135, 0, 3477, 987, 144, 0, 5966, 1341, 266, 0, 4816, -884, 327, 0, -616, 2032, 568, 2, -1013, 894, 236, 0, -160, -193, -58, 1, 1898, -1352, -351, 0, 3292, -1428, -348, 0, 4087, -348, -26, 0, 5571, -401, -14, 0, 3435, 824, 296, 0, -2469, 691, 152, 0, -3147, -463, -188, 0, -5676, -972, -379, 0, -4569, 1211, 263, 0, 2195, -1728, -1123, 2, 2345, -575, -620, 0, 3623, 51, -529, 1, 4838, -601, -1012, 0, -96, -578, -249, 0, -1221, 71, 219, 0, -2563, -536, 147, 0, -3553, 99, 587, 2, -4118, -2362, -449, 0, -1149, 1330, 782, 0, 69, 1949, 878, 0, 116, 3304, 1489, 0, 356, -1655, -736, 0, 356, -1655, -736, 0, 1393, -833, -430, 1, 1228, 389, 109, 0, 2337, 1225, 418, 1, 3686, 761, 151, 0, -25, 861, 375, 1, -1080, 50, 74, 0, -2370, 571, 364, 1, -2523, 1897, 947, 0, -915, -1190, -472, 0, -2086, -2076, -800, 0
};

__constant int RG_ATOMS[32 * 2 * 4] = {
    1450, 0, 0, 3, 2750, 0, 0, 0, 1450, 0, 0, 3, 2750, 0, 0, 0, 1450, 0, 0, 3, 2750, 0, 0, 0, 1450, 0, 0, 0, 2750, 0, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 3, 2750, 750, 0, 3, 1450, 0, 0, 0, 2750, 750, 0, 2, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 3, 2750, 750, 0, 3, 1450, 0, 0, 2, 2750, 0, 0, 0, 1450, 0, 0, 1, 2750, 0, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 1, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 1, 2750, 750, 0, 0, 1450, 0, 0, 1, 2750, 750, 0, 2, 1450, 0, 0, 0, 2750, 750, 0, 1, 1450, 0, 0, 2, 2750, 750, 0, 2, 1450, 0, 0, 0, 2750, 750, 0, 2, 1450, 0, 0, 1, 2750, 750, 0, 2, 1450, 0, 0, 0, 2750, 750, 0, 2, 1450, 0, 0, 0, 2750, 750, 0, 4, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0, 1450, 0, 0, 0, 2750, 750, 0, 0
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

    int scaf_idx = (int)(seed[0] & 31u);
    int r1 = (int)(seed[1] & 31u);
    int r2 = (int)(seed[2] & 31u);
    int r3 = (int)(seed[3] & 31u);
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
