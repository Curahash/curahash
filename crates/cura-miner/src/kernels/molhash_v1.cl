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

__constant uchar SCAF_BASE_ROT[32] = { 2, 2, 1, 0, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 2, 2, 2, 3, 2, 2, 2, 2, 2, 2, 3, 3, 2, 2, 1, 1, 1 };
__constant uchar RG_ROT[32]       = { 0, 1, 2, 1, 0, 0, 0, 0, 1, 1, 1, 2, 2, 1, 2, 1, 2, 3, 1, 2, 2, 2, 0, 1, 1, 1, 1, 1, 1, 1, 2, 2 };

// 8 scaffolds * 12 core atoms * 4 ints (x, y, z, kind)
__constant int SCAF_ATOMS[32 * 12 * 4] = {
    -1734, 3873, -1037, 2, -2177, 2763, -810, 0, -3511, 2565, -802, 2, -1408, 1546, -506, 0, -1966, 515, 143, 0, -1328, -658, 492, 1, -2116, -1683, 1205, 0, -2261, -3083, 659, 0, -3448, -2173, 686, 0, 94, -723, 407, 0, 816, -1781, 973, 0, 2217, -1855, 896, 0, -2266, 3129, -1916, 2, -2478, 2457, -924, 0, -3647, 2596, -263, 2, -1591, 1442, -331, 0, -2066, 491, 484, 0, -1337, -529, 1073, 1, -1988, -1459, 2014, 0, -2597, -2649, 1285, 0, 4, -734, 666, 0, 758, -1842, 1081, 0, 2086, -2055, 671, 0, 2803, -3277, 1188, 0, 4435, 436, 404, 2, 3351, 992, 466, 0, 3261, 2299, 780, 2, 2029, 344, 218, 0, 2002, -1000, -119, 0, 765, -1609, -352, 0, 732, -3068, -718, 0, -415, -833, -235, 0, -1715, -1346, -448, 0, -2860, -543, -323, 0, -4218, -1146, -562, 0, -2707, 805, 26, 0, 3964, -1196, -416, 1, 2731, -580, -371, 0, 2673, 703, -717, 1, 1456, 1278, -643, 0, 291, 636, -221, 0, -1011, 1226, -129, 0, -1198, 2683, -488, 0, -2116, 425, 252, 0, -3508, 1009, 296, 0, -1889, -915, 625, 0, -2999, -1822, 1089, 0, -590, -1445, 544, 0, 3713, -1558, -330, 1, 3546, -252, 47, 0, 4497, 479, 290, 2, 2137, 212, 139, 0, 1161, -690, -157, 1, -119, -257, -69, 0, -1195, -1118, -354, 0, -901, -2546, -757, 0, -2536, -651, -311, 0, -3679, -1578, -652, 0, -2788, 670, 105, 0, -4182, 1226, 223, 0, 4221, -504, 610, 1, 3388, 576, 549, 0, 3812, 1719, 688, 2, 2001, 246, 315, 0, 1529, -980, 166, 1, 176, -822, -28, 0, -806, -1796, -230, 0, -2146, -1403, -404, 0, -3176, -2485, -610, 0, -2494, -28, -405, 0, -3941, 376, -591, 0, -1509, 975, -167, 0, 4237, -591, 327, 1, 3361, 446, 535, 0, 3787, 1529, 928, 2, 1969, 126, 263, 0, 1517, -1054, -137, 1, 162, -853, -239, 0, -861, -1726, -616, 0, -2188, -1250, -634, 0, -3277, -2217, -1030, 0, -2485, 88, -252, 0, -3924, 558, -282, 0, -1447, 991, 113, 0, 4222, -143, -916, 1, 3363, 928, -890, 0, 3789, 2050, -1158, 2, 1992, 587, -533, 0, 1611, -648, -269, 1, 258, -655, 36, 0, -486, -1800, 367, 0, -1855, -1707, 664, 0, -2592, -2976, 1007, 0, -2491, -448, 654, 0, -3967, -345, 977, 0, -1771, 727, 280, 0, 4395, 415, 463, 1, 3452, -567, 453, 0, 3776, -1739, 609, 2, 2091, -140, 252, 0, 1519, 1103, 57, 0, 112, 932, -86, 0, -952, 1821, -306, 0, -2268, 1337, -404, 0, -3371, 2334, -647, 0, -2528, -45, -254, 0, -3948, -558, -359, 0, -1459, -970, -69, 0, -4027, -234, 96, 1, -2837, 417, -101, 0, -2823, 1612, -377, 2, -1656, -458, 4, 0, -1839, -1799, 41, 1, -597, -2293, 51, 1, 390, -1351, 35, 0, 1775, -1504, 22, 0, 2567, -348, -5, 0, 4064, -522, -43, 0, 1961, 930, -9, 0, 2828, 2171, -63, 0, 1407, -2583, -596, 2, 1389, -1398, -291, 0, 2638, -661, -38, 0, 2584, 637, 294, 0, 3814, 1447, 565, 0, 1406, 1357, 421, 2, 218, 710, 194, 0, -951, 1458, 328, 0, -2209, 868, 113, 0, -3449, 1706, 267, 0, -2284, -496, -243, 0, -3606, -1173, -484, 0, -4534, -89, 42, 1, -3461, -937, 17, 0, -3615, -2146, 128, 2, -2110, -327, -105, 0, -1912, 926, -691, 0, -620, 1473, -792, 0, -463, 2827, -1434, 0, 499, 745, -300, 0, 1828, 1220, -367, 0, 2921, 479, 118, 0, 4307, 1053, 9, 0, 2690, -773, 710, 0, 5232, -105, 101, 1, 3939, -543, 348, 0, 3779, -1698, 1024, 1, 2525, -2127, 1259, 0, 1365, -1540, 913, 1, 1559, -382, 248, 0, 2796, 169, -58, 0, 2664, 1364, -720, 1, 1365, 1532, -830, 0, 619, 509, -263, 1, -812, 427, -237, 0, -1467, -690, 291, 0, 5251, -97, 16, 1, 3979, 436, 150, 0, 3888, 1750, 423, 1, 2663, 2291, 550, 0, 1475, 1682, 423, 1, 1598, 365, 150, 0, 2805, -305, 11, 0, 2451, -1637, -234, 0, 1133, -1826, -269, 1, 595, -584, -46, 1, -826, -419, -60, 0, -1431, 825, 128, 0, 3690, 1661, -83, 1, 3285, 365, 65, 0, 4090, -546, 213, 2, 1829, 209, 28, 0, 1089, -961, 137, 0, 1500, -2376, 312, 0, -232, -563, 55, 1, -1402, -1319, 116, 0, -2605, -719, 11, 0, -3883, -1504, 73, 0, -2643, 745, -170, 0, -3976, 1431, -292, 0, 2033, -2373, 616, 1, 2381, -1063, 271, 0, 3435, -552, 922, 1, 3787, 704, 649, 0, 4881, 1219, 1313, 1, 3190, 1482, -252, 1, 2134, 943, -885, 0, 1670, -342, -674, 0, 483, -857, -1436, 0, -853, -458, -854, 0, -1432, 774, -1177, 0, -2670, 1165, -641, 0, 1582, 1866, -123, 2, 1715, 654, -5, 0, 714, -294, 48, 1, -677, -107, -17, 0, -1290, 1135, -156, 0, -2692, 1253, -213, 0, -3287, 2629, -370, 0, -3502, 100, -99, 0, -5006, 214, -158, 0, -2882, -1165, 6, 0, -3681, -2438, 90, 0, -1479, -1248, 60, 0, 1563, 1833, -407, 2, 1713, 633, -209, 0, 729, -309, 13, 1, -664, -125, 62, 0, -1294, 1104, -105, 0, -2696, 1218, -40, 0, -3311, 2582, -226, 0, -3489, 66, 168, 0, -4992, 183, 239, 0, -2851, -1177, 368, 0, -3630, -2438, 636, 0, -1449, -1257, 300, 0, 1316, -1469, -2163, 2, 581, -684, -1559, 0, 973, 41, -444, 1, 2208, -17, 234, 0, 3360, -628, -266, 0, 4544, -616, 481, 0, 4592, -17, 1744, 0, 5853, -14, 2551, 0, 3441, 600, 2238, 0, 2262, 606, 1487, 0, -760, -405, -2047, 0, -1169, -505, -3368, 0, 776, -2054, 531, 2, 1200, -923, 324, 0, 419, 204, 120, 1, -987, 277, -2, 0, -1552, 1546, -159, 0, -2941, 1724, -314, 0, -3470, 3122, -482, 0, -3789, 596, -318, 0, -5279, 721, -511, 0, -3220, -690, -171, 0, -4069, -1939, -159, 0, -1830, -829, -2, 0, 790, 1475, 916, 2, 1041, 456, 281, 0, 90, -413, -221, 1, -1314, -325, -157, 0, -2017, 702, 477, 0, -3427, 730, 470, 0, -4140, 1881, 1130, 0, -4140, -299, -175, 0, -5644, -308, -231, 0, -3429, -1327, -804, 0, -2034, -1339, -793, 0, 2423, 52, 0, 0, 879, -1417, 1537, 2, 1103, -591, 664, 0, 151, 112, -47, 1, -1251, 30, 44, 0, -1997, 838, -819, 0, -3402, 812, -820, 0, -4142, 1683, -1790, 0, -4073, -66, 50, 0, -5571, -162, 82, 0, -3325, -833, 943, 0, -1927, -790, 940, 0, 2453, -245, 256, 0, 1042, -1688, 961, 2, 1309, -700, 289, 0, 419, 236, -205, 1, -987, 242, -67, 0, -1710, -721, 631, 0, -3111, -640, 748, 0, -3822, -1709, 1538, 0, -3807, 441, 159, 0, -5307, 545, 288, 0, -3084, 1387, -600, 0, -3761, 2536, -1303, 0, -1684, 1288, -680, 0, 1015, 1943, -163, 2, 1301, 752, -127, 0, 440, -306, 100, 1, -969, -256, 202, 0, -1728, 888, -26, 0, -3133, 863, 61, 0, -3885, 2139, -217, 0, -3794, -333, 416, 0, -5298, -389, 516, 0, -3029, -1503, 619, 0, -3672, -2819, 975, 0, -1629, -1444, 521, 0, 1122, 1878, -622, 2, 1353, 726, -276, 0, 437, -255, 54, 1, -966, -170, 76, 0, -1671, -1316, 450, 0, -3076, -1328, 506, 0, -3768, -2602, 915, 0, -3796, -151, 204, 0, -5304, -141, 261, 0, -3088, 999, -212, 0, -3794, 2275, -588, 0, -1681, 978, -256, 0, -587, -3314, -666, 2, 142, -2416, -1048, 0, 1258, -2678, -1808, 2, 1715, -1430, -2329, 0, 1241, -409, -1315, 0, 2290, -213, -201, 0, 3390, 651, -608, 1, 4114, 1345, 342, 0, 3828, 1379, 1534, 2, 5315, 2057, -220, 0, 42, -1046, -828, 1, -1004, -353, -159, 0, 6280, -829, -1034, 1, 5894, -179, 473, 3, 6377, 1178, 520, 2, 6299, -1188, 1425, 2, 4124, -138, 416, 0, 3373, -927, 1285, 0, 1978, -889, 1215, 0, 1327, -78, 273, 0, -82, -122, 255, 1, -933, 540, -614, 0, -602, 1309, -1507, 2, -2389, 283, -407, 0, -767, -723, -2562, 2, -1420, -342, -1425, 0, -2588, 399, -1554, 0, -3298, 805, -412, 0, -4569, 1592, -582, 0, -2829, 432, 867, 0, -3566, 827, 2117, 0, -1641, -310, 979, 0, -935, -677, -165, 0, 201, -1437, -51, 2, 1399, -783, 150, 0, 1595, 598, 85, 0, 5459, 5, 1272, 1, 4801, -370, 133, 0, 5413, -847, -815, 2, 3320, -227, 115, 0, 2648, 667, 955, 0, 1252, 762, 904, 0, 502, -28, 17, 0, -965, 75, -31, 0, -1774, -1049, 176, 0, -3177, -969, 130, 0, -3976, -2221, 378, 0, -3799, 266, -163, 0, 4394, 330, 351, 1, 3403, -616, 346, 0, 3716, -1796, 488, 2, 2054, -124, 176, 0, 1524, 1138, -28, 0, 114, 990, -119, 0, -969, 1860, -309, 0, -2278, 1338, -343, 0, -3418, 2305, -542, 0, -2501, -58, -216, 0, -3914, -599, -253, 0, -1414, -948, 9, 0, 4468, 468, 64, 1, 3615, -575, 312, 0, 4102, -1666, 601, 2, 2198, -285, 185, 0, 1545, 920, 42, 0, 117, 790, -55, 0, -869, 1789, -213, 0, -2232, 1466, -283, 0, -3221, 2590, -455, 0, -2636, 123, -168, 0, -4106, -231, -232, 0, -1665, -916, -53, 0, 4134, -293, 211, 1, 2937, 381, 208, 0, 2931, 1598, 338, 2, 1708, -479, 38, 0, 2015, -1801, -90, 1, 1033, -2705, -244, 1, -247, -2272, -275, 0, -649, -934, -160, 0, -2020, -517, -205, 0, -3106, -1551, -427, 0, -2362, 846, -7, 0, -3810, 1279, 12, 0
};

__constant int RG_ATOMS[32 * 2 * 4] = {
    1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 4, 2650, -380, 320, 4, 1450, 420, 0, 4, 2650, -380, 320, 4, 1450, 420, 0, 0, 2650, -380, 320, 4, 1450, 420, 0, 0, 2650, -380, 320, 4, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 2, 2650, -380, 320, 0, 1450, 420, 0, 2, 2650, -380, 320, 0, 1450, 420, 0, 2, 2650, -380, 320, 0, 1450, 420, 0, 2, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 2, 1450, 420, 0, 3, 2650, -380, 320, 2, 1450, 420, 0, 3, 2650, -380, 320, 2, 1450, 420, 0, 0, 2650, -380, 320, 0, 1450, 420, 0, 0, 2650, -380, 320, 1, 1450, 420, 0, 0, 2650, -380, 320, 1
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
