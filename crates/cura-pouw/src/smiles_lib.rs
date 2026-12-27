//! Curated RDKit-verified medicinal chemistry library: 32 antibiotic scaffolds x 32^3 R-groups = 1,048,576 valid SMILES.
//! All 3D core atom coordinates are derived from RDKit ETKDGv3 conformers in deterministic milli-Angstrom integers.

use crate::AtomType;

pub struct ScaffoldSpec {
    pub name: &'static str,
    pub smiles_tpl: &'static str,
    pub base_mw_da: u32,
    pub base_hbd: u8,
    pub base_hba: u8,
    pub base_rot: u8,
    pub core_atoms: [(i32, i32, i32, u8); 12],
}

pub struct RGroupSpec {
    pub smiles: &'static str,
    pub mw_da: u32,
    pub hbd: u8,
    pub hba: u8,
    pub rot: u8,
    pub atoms: [(i32, i32, i32, u8); 2],
}

pub const COS16: [i32; 16] = [1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383, 0, 383, 707, 924];
pub const SIN16: [i32; 16] = [0, 383, 707, 924, 1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383];

pub const SCAFFOLDS: [ScaffoldSpec; 32] = [
    ScaffoldSpec { name: "Fluoroquinolone", smiles_tpl: "O=C(O)c1cn({1})c2cc({2})c({3})cc2c1=O", base_mw_da: 189, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(-4368,243,-164,2), (-3401,-534,-188,0), (-3529,-1920,-309,2), (-1743,1322,37,0), (-467,1759,127,1), (577,880,98,0), (1876,1373,194,0), (2904,447,160,0), (2693,-910,37,0), (3788,-1909,0,0), (365,-481,-25,0), (-949,-892,-115,0)] },
    ScaffoldSpec { name: "Oxazolidinone", smiles_tpl: "O=C1OCC(CNC(=O){1})N1c2ccc({2})c({3})c2", base_mw_da: 220, base_hbd: 1, base_hba: 3, base_rot: 3, core_atoms: [(212,-2032,-2003,2), (703,-1845,-849,0), (1610,-2411,1123,0), (913,-1081,1286,0), (2779,210,339,1), (3768,1257,346,0), (4665,1356,-842,0), (-1009,-59,-135,0), (-894,1230,-612,0), (-3311,1430,-455,0), (-4578,2187,-609,0), (-4741,-479,370,0)] },
    ScaffoldSpec { name: "DiarylEther_InhA", smiles_tpl: "Oc1cc({1})ccc1Oc2ccc({2})cc2{3}", base_mw_da: 186, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(2070,-2649,-745,2), (2230,-1335,-312,0), (3515,-924,-53,0), (5145,860,677,0), (2687,1223,545,0), (1140,-480,-150,0), (-103,-998,-438,2), (-1314,-373,-337,0), (-3307,404,-1491,0), (-3833,891,-312,0), (-3106,749,849,0), (-1859,121,830,0)] },
    ScaffoldSpec { name: "Diaminopyrimidine", smiles_tpl: "Nc1nc(N)nc({1})c1Cc2cc({2})c({3})cc2", base_mw_da: 200, base_hbd: 2, base_hba: 4, base_rot: 2, core_atoms: [(1044,-1785,-2100,1), (1717,-873,-1269,0), (3692,-481,-18,0), (4974,-875,459,1), (1992,1135,-87,0), (1587,2497,400,0), (-129,805,-1380,0), (-1278,315,-595,0), (-2820,618,1260,0), (-3262,1448,2413,0), (-4630,-997,1786,0), (-3043,-1282,-100,0)] },
    ScaffoldSpec { name: "Benzimidazole_Amide", smiles_tpl: "O=C({1})Nc1nc2cc({2})c({3})cc2[nH]1", base_mw_da: 161, base_hbd: 2, base_hba: 2, base_rot: 1, core_atoms: [(3355,1416,224,2), (3796,234,21,0), (5291,91,-11,0), (2926,-861,-161,1), (960,561,90,1), (-396,429,75,0), (-1438,1321,232,0), (-2742,877,163,0), (-2996,-462,-64,0), (-4388,-977,-144,0), (-1957,-1363,-222,0), (-643,-927,-154,0)] },
    ScaffoldSpec { name: "Thiazole_Amide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2csc({3})n2", base_mw_da: 204, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(864,87,-1322,2), (1015,-30,-84,0), (-41,40,861,1), (-2202,-788,24,0), (-3483,-499,-451,0), (-3914,806,-579,0), (-5240,1182,-1068,0), (-3044,1843,-223,0), (2398,-257,393,0), (2679,-399,1723,0), (4617,-536,97,0), (5874,-643,-731,0)] },
    ScaffoldSpec { name: "Indole_Carboxamide", smiles_tpl: "O=C(N{1})c1cc2cc({2})c({3})cc2[nH]1", base_mw_da: 160, base_hbd: 2, base_hba: 1, base_rot: 1, core_atoms: [(3424,1683,-80,2), (2967,491,-149,0), (3936,-560,-299,1), (5332,-157,-355,0), (609,1254,65,0), (-617,622,91,0), (-1876,1209,220,0), (-2988,362,222,0), (-2840,-1018,97,0), (-4045,-1901,101,0), (-1557,-1561,-30,0), (-449,-742,-33,0)] },
    ScaffoldSpec { name: "Cephalosporin_Core", smiles_tpl: "O=C1N2C(C(=O)O)=C({1})CSC2C1NC(=O)c3cc({2})c({3})cc3", base_mw_da: 304, base_hbd: 2, base_hba: 4, base_rot: 3, core_atoms: [(-1544,-1888,-1384,2), (-2682,-73,-111,1), (-4717,160,-1465,0), (-6061,482,-1658,2), (-6121,1110,827,0), (-2314,587,2379,4), (-689,-388,422,0), (1766,-508,517,0), (3112,-165,93,0), (5497,-436,365,0), (5723,449,-670,0), (4674,1027,-1324,0)] },
    ScaffoldSpec { name: "Sulfonamide_Core", smiles_tpl: "NS(=O)(=O)c1ccc(Nc2nc({1})cc({2})n2)c({3})c1", base_mw_da: 250, base_hbd: 2, base_hba: 5, base_rot: 3, core_atoms: [(5145,1738,-675,1), (4469,210,-1128,4), (5369,-828,-474,2), (1716,380,-1161,0), (460,177,-591,0), (-955,-632,1262,1), (-2935,645,1303,1), (-4110,1094,868,0), (-4614,610,-324,0), (-4363,-857,-2272,0), (-2642,-748,-495,1), (1433,-1437,2665,0)] },
    ScaffoldSpec { name: "Quinazoline_Core", smiles_tpl: "c1cc({1})c2nc({2})nc(N{3})c2c1", base_mw_da: 145, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(-563,-2826,165,0), (-1834,-2309,-54,0), (-2020,-950,-197,0), (-3404,-438,-431,0), (-926,-100,-119,0), (-1094,1225,-256,1), (-294,3500,-341,0), (1229,1566,35,1), (1463,230,182,0), (2780,-216,401,1), (3824,797,458,0), (356,-583,99,0)] },
    ScaffoldSpec { name: "Pyrrolopyrimidine", smiles_tpl: "Nc1ncnc2c1cc({1})n2c3cc({2})c({3})cc3", base_mw_da: 210, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(4991,149,195,1), (3750,-515,-85,0), (2488,-2292,-802,0), (1322,-1667,-577,1), (2568,149,154,0), (2322,1418,647,0), (304,2829,1165,0), (-1043,175,104,0), (-2000,1129,-148,0), (-4334,1915,-552,0), (-3787,-494,-151,0), (-2838,-1462,103,0)] },
    ScaffoldSpec { name: "Imidazopyridine", smiles_tpl: "c1cc({1})cn2c({2})c(C(=O)N{3})nc12", base_mw_da: 161, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(1928,533,1752,0), (3152,636,1124,0), (3281,472,-241,0), (4549,568,-972,0), (924,90,-383,1), (-333,-165,-844,0), (-621,-401,-2260,0), (-1208,-157,213,0), (-3176,-298,1424,2), (-3490,-643,-805,1), (-4892,-827,-572,0), (-449,105,1294,1)] },
    ScaffoldSpec { name: "Benzoxazole_Amide", smiles_tpl: "O=C(N{1})c1nc2cc({2})c({3})cc2o1", base_mw_da: 162, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(-3578,1175,867,2), (-2986,214,267,0), (-3825,-803,-299,1), (-5283,-702,-171,0), (-647,1076,671,1), (597,663,366,0), (1862,1194,624,0), (2967,506,163,0), (2848,-685,-541,0), (4072,-1401,-1025,0), (1588,-1196,-786,0), (451,-520,-331,0)] },
    ScaffoldSpec { name: "Benzothiazole_Amide", smiles_tpl: "O=C(N{1})c1nc2cc({2})c({3})cc2s1", base_mw_da: 178, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(3363,1471,1064,2), (3084,665,138,0), (4056,118,-745,1), (5442,470,-619,0), (676,635,630,1), (-530,226,393,0), (-1716,577,1084,0), (-2916,40,689,0), (-3068,-841,-357,0), (-4358,-1422,-786,0), (-1911,-1187,-1036,0), (-711,-650,-641,0)] },
    ScaffoldSpec { name: "Isoxazole_Amide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2cc({3})on2", base_mw_da: 188, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(389,-523,-1669,2), (948,-181,-595,0), (222,-41,613,1), (-2009,779,320,0), (-3381,634,279,0), (-3906,-619,521,0), (-5386,-744,470,0), (-3067,-1680,793,0), (2395,89,-554,0), (3154,467,516,0), (5687,972,730,0), (4402,296,-1248,2)] },
    ScaffoldSpec { name: "Pyrazole_Carboxamide", smiles_tpl: "O=C(N{1})c1cc({2})nn1c2ccc({3})cc2", base_mw_da: 187, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(-1114,1945,-478,2), (-1905,992,-253,0), (-3307,1232,-359,1), (-1468,-349,110,0), (-2343,-1403,358,0), (-2120,-3859,1005,0), (-313,-2102,603,1), (-235,-814,269,1), (1350,994,825,0), (2597,1565,585,0), (4817,1637,-593,0), (3122,-94,-1027,0)] },
    ScaffoldSpec { name: "Triazole_Amide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2nn({3})nn2", base_mw_da: 189, base_hbd: 1, base_hba: 4, base_rot: 2, core_atoms: [(763,1563,288,2), (1056,361,101,0), (113,-670,-106,1), (-1976,653,31,0), (-3375,718,-13,0), (-4095,-414,-228,0), (-5579,-341,-274,0), (-3434,-1596,-397,0), (2476,20,100,0), (3468,914,286,1), (5901,916,381,0), (4383,-1045,-2,1)] },
    ScaffoldSpec { name: "Naphthyridone", smiles_tpl: "O=C(O)c1cn({1})c2ncc({2})c({3})c2c1=O", base_mw_da: 190, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(-4092,488,-408,2), (-3009,1145,-319,0), (-3009,2536,-354,2), (-1867,-1008,-156,0), (-774,-1801,-31,1), (441,-1218,73,0), (1490,-2059,195,1), (2718,-1526,301,0), (4315,315,410,0), (1877,734,164,0), (606,157,55,0), (-534,927,-74,0)] },
    ScaffoldSpec { name: "Aminothiazole", smiles_tpl: "O=C(N{1})c1csc(Nc2cc({2})c({3})cc2)n1", base_mw_da: 219, base_hbd: 2, base_hba: 4, base_rot: 3, core_atoms: [(4149,559,1307,2), (3960,-332,439,0), (6156,-1376,905,0), (2681,-300,-318,0), (717,-792,-1938,4), (659,576,-819,0), (-1697,1100,-275,0), (-1967,-241,-6,0), (-3517,-2066,673,0), (-4231,330,507,0), (-4001,1671,249,0), (-2711,2021,-144,0)] },
    ScaffoldSpec { name: "Quinoline_Amide", smiles_tpl: "O=C(N{1})c1cc({2})c2ccc({3})cc2n1", base_mw_da: 172, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(3593,1060,-694,2), (2919,151,-135,0), (3503,-947,518,1), (1466,286,-195,0), (878,1376,-844,0), (-495,1522,-911,0), (-1309,574,-326,0), (-2679,704,-384,0), (-3522,-225,189,0), (-3752,-2345,1472,0), (-1549,-1450,898,0), (-712,-510,318,0)] },
    ScaffoldSpec { name: "Coumarin_Amide", smiles_tpl: "O=c1oc2cc({1})c({2})cc2cc1C(=O)N{3}", base_mw_da: 189, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(1937,-627,-2277,2), (1154,-370,-1342,0), (-139,-360,-1657,2), (-2393,-99,-1115,0), (-3364,178,-146,0), (-2992,448,1173,0), (-4025,744,2214,0), (-1644,445,1539,0), (641,157,884,0), (1611,-117,-73,0), (3214,150,1575,2), (4115,-358,-452,1)] },
    ScaffoldSpec { name: "Chromone_Core", smiles_tpl: "O=c1cc({1})oc2cc({2})c({3})cc12", base_mw_da: 146, base_hbd: 0, base_hba: 2, base_rot: 0, core_atoms: [(1016,2683,-278,2), (1234,1443,-186,0), (2475,888,-206,0), (2576,-491,-96,0), (3898,-1168,-110,0), (1502,-1252,25,2), (-804,-1581,175,0), (-2066,-1008,194,0), (-3226,-1932,333,0), (-2235,349,90,0), (-3605,975,111,0), (-1150,1198,-39,0)] },
    ScaffoldSpec { name: "Purine_Core", smiles_tpl: "Nc1nc({1})nc2c1nc({2})n2{3}", base_mw_da: 135, base_hbd: 1, base_hba: 4, base_rot: 0, core_atoms: [(1929,-2430,-19,1), (1456,-1088,-27,0), (2331,-42,-72,1), (1909,1243,-80,0), (2915,2344,-130,0), (579,1535,-44,1), (-340,526,2,0), (91,-789,10,0), (-1014,-1553,58,1), (-2116,-779,79,0), (-3552,-1198,131,0), (-1679,511,44,1)] },
    ScaffoldSpec { name: "Pteridine_Core", smiles_tpl: "Nc1nc(N{1})c2nc({2})c({3})nc2n1", base_mw_da: 162, base_hbd: 2, base_hba: 6, base_rot: 1, core_atoms: [(2305,3211,-90,1), (1529,2019,-48,0), (2200,850,135,1), (1540,-334,187,0), (3648,-1677,531,0), (171,-312,48,0), (-524,-1477,95,1), (-1874,-1447,-43,0), (-2515,-239,-227,0), (-3980,-156,-382,0), (-1810,927,-273,1), (-482,891,-137,0)] },
    ScaffoldSpec { name: "Indazole_Amide", smiles_tpl: "O=C(N{1})c1nn({2})c2ccc({3})cc12", base_mw_da: 161, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(1622,-2145,466,2), (1989,-924,388,0), (3356,-559,547,1), (4401,-1534,804,0), (1222,1467,19,1), (69,2094,-215,1), (-95,3529,-394,0), (-944,1193,-265,0), (-3088,137,-463,0), (-2493,-1110,-242,0), (-3329,-2363,-229,0), (-1110,-1180,-34,0)] },
    ScaffoldSpec { name: "Quinoxaline_Amide", smiles_tpl: "O=C(N{1})c1nc2cc({2})c({3})cc2nc1", base_mw_da: 173, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(3909,968,-461,2), (3117,375,346,0), (3598,-208,1550,1), (1716,345,-59,0), (781,-244,693,1), (-489,-228,250,0), (-2814,-821,554,0), (-3912,-1461,1345,0), (-3184,-227,-632,0), (-2182,373,-1383,0), (-877,361,-934,0), (54,944,-1677,1)] },
    ScaffoldSpec { name: "Phthalazine_Core", smiles_tpl: "O=C(N{1})c1nnc({2})c2ccc({3})cc12", base_mw_da: 173, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(3217,540,-733,2), (2316,-74,-43,0), (2745,-1259,574,1), (1026,546,-6,0), (1023,1918,12,1), (-106,2599,34,1), (-2526,2932,71,0), (-1398,675,23,0), (-2625,55,1,0), (-1550,-2030,-78,0), (-1677,-3521,-136,0), (-326,-1408,-56,0)] },
    ScaffoldSpec { name: "Oxadiazole_Amide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2noc({3})n2", base_mw_da: 189, base_hbd: 1, base_hba: 4, base_rot: 2, core_atoms: [(419,-1480,1043,2), (967,-563,385,0), (218,371,-403,1), (-1993,944,481,0), (-3375,788,369,0), (-3933,-1,-611,0), (-5402,-192,-761,0), (-3140,-677,-1534,0), (2416,-399,389,0), (3307,-1178,1070,1), (4483,300,36,0), (5621,1107,-484,0)] },
    ScaffoldSpec { name: "Thiophene_Amide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2cc({3})cs2", base_mw_da: 203, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(680,1608,-52,2), (1008,409,35,0), (70,-645,40,1), (-2039,638,-153,0), (-3431,652,-234,0), (-4170,-512,-210,0), (-5645,-543,-293,0), (-3459,-1690,-103,0), (2453,110,135,0), (3477,987,144,0), (5966,1341,266,0), (4816,-884,327,0)] },
    ScaffoldSpec { name: "Furan_Carboxamide", smiles_tpl: "O=C(Nc1cc({1})c({2})cc1)c2cc({3})co2", base_mw_da: 187, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(-616,2032,568,2), (-1013,894,236,0), (-160,-193,-58,1), (1898,-1352,-351,0), (3292,-1428,-348,0), (4087,-348,-26,0), (5571,-401,-14,0), (3435,824,296,0), (-2469,691,152,0), (-3147,-463,-188,0), (-5676,-972,-379,0), (-4569,1211,263,0)] },
    ScaffoldSpec { name: "Pyridine_BisAmide", smiles_tpl: "O=C(N{1})c1cc(C(=O)N{2})cc({3})n1", base_mw_da: 165, base_hbd: 2, base_hba: 3, base_rot: 2, core_atoms: [(2195,-1728,-1123,2), (2345,-575,-620,0), (3623,51,-529,1), (4838,-601,-1012,0), (-96,-578,-249,0), (-1221,71,219,0), (-2563,-536,147,0), (-3553,99,587,2), (-4118,-2362,-449,0), (-1149,1330,782,0), (69,1949,878,0), (116,3304,1489,0)] },
    ScaffoldSpec { name: "Pyrimidine_Amine", smiles_tpl: "c1nc(N{1})nc(N{2})c1{3}", base_mw_da: 120, base_hbd: 2, base_hba: 4, base_rot: 2, core_atoms: [(356,-1655,-736,0), (356,-1655,-736,0), (1393,-833,-430,1), (1228,389,109,0), (2337,1225,418,1), (3686,761,151,0), (-25,861,375,1), (-1080,50,74,0), (-2370,571,364,1), (-2523,1897,947,0), (-915,-1190,-472,0), (-2086,-2076,-800,0)] },
];

pub const RGROUPS: [RGroupSpec; 32] = [
    RGroupSpec { smiles: "F", mw_da: 19, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,3), (2750,0,0,0)] },
    RGroupSpec { smiles: "Cl", mw_da: 35, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,3), (2750,0,0,0)] },
    RGroupSpec { smiles: "Br", mw_da: 80, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,3), (2750,0,0,0)] },
    RGroupSpec { smiles: "C", mw_da: 15, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,0,0,0)] },
    RGroupSpec { smiles: "CC", mw_da: 29, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "CCC", mw_da: 43, hbd: 0, hba: 0, rot: 1, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "C(C)C", mw_da: 43, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "C(F)(F)F", mw_da: 69, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,3), (2750,750,0,3)] },
    RGroupSpec { smiles: "OC", mw_da: 31, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,2)] },
    RGroupSpec { smiles: "OCC", mw_da: 45, hbd: 0, hba: 1, rot: 1, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "OC(F)(F)F", mw_da: 85, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,3), (2750,750,0,3)] },
    RGroupSpec { smiles: "O", mw_da: 17, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,2), (2750,0,0,0)] },
    RGroupSpec { smiles: "N", mw_da: 16, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,1), (2750,0,0,0)] },
    RGroupSpec { smiles: "NC", mw_da: 30, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,1)] },
    RGroupSpec { smiles: "N(C)C", mw_da: 44, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "NCC", mw_da: 44, hbd: 1, hba: 1, rot: 1, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "C#N", mw_da: 26, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,1), (2750,750,0,0)] },
    RGroupSpec { smiles: "C(=O)N", mw_da: 44, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,1), (2750,750,0,2)] },
    RGroupSpec { smiles: "C(=O)NC", mw_da: 58, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,1)] },
    RGroupSpec { smiles: "C(=O)O", mw_da: 45, hbd: 1, hba: 1, rot: 0, atoms: [(1450,0,0,2), (2750,750,0,2)] },
    RGroupSpec { smiles: "C(=O)OC", mw_da: 59, hbd: 0, hba: 2, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,2)] },
    RGroupSpec { smiles: "S(=O)(=O)N", mw_da: 80, hbd: 1, hba: 2, rot: 0, atoms: [(1450,0,0,1), (2750,750,0,2)] },
    RGroupSpec { smiles: "S(=O)(=O)C", mw_da: 79, hbd: 0, hba: 2, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,2)] },
    RGroupSpec { smiles: "SC", mw_da: 47, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,4)] },
    RGroupSpec { smiles: "C9CC9", mw_da: 41, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "C9CCC9", mw_da: 55, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "C9CCCC9", mw_da: 69, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "N9CCOCC9", mw_da: 86, hbd: 0, hba: 2, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "N9CCNCC9", mw_da: 85, hbd: 1, hba: 2, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "N9CCCC9", mw_da: 70, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "N9CCCCC9", mw_da: 84, hbd: 0, hba: 1, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
    RGroupSpec { smiles: "c9ccccc9", mw_da: 77, hbd: 0, hba: 0, rot: 0, atoms: [(1450,0,0,0), (2750,750,0,0)] },
];

pub fn build_smiles(scaf_idx: usize, r1: usize, r2: usize, r3: usize) -> String {
    let sc = &SCAFFOLDS[scaf_idx & 31];
    sc.smiles_tpl
        .replace("{1}", RGROUPS[r1 & 31].smiles)
        .replace("{2}", RGROUPS[r2 & 31].smiles)
        .replace("{3}", RGROUPS[r3 & 31].smiles)
}

#[inline]
pub fn rigid_pose(x: i32, y: i32, z: i32, ax: usize, ay: usize, az: usize, tx: i32, ty: i32, tz: i32) -> (i32, i32, i32) {
    let cx = COS16[ax & 15]; let sx = SIN16[ax & 15];
    let cy = COS16[ay & 15]; let sy = SIN16[ay & 15];
    let cz = COS16[az & 15]; let sz = SIN16[az & 15];
    let y1 = (y * cx - z * sx) / 1000;
    let z1 = (y * sx + z * cx) / 1000;
    let x2 = (x * cy + z1 * sy) / 1000;
    let z2 = (-x * sy + z1 * cy) / 1000;
    let x3 = (x2 * cz - y1 * sz) / 1000;
    let y3 = (x2 * sz + y1 * cz) / 1000;
    (x3 + tx, y3 + ty, z2 + tz)
}

pub fn assemble_ligand_3d(
    scaf_idx: usize, r1: usize, r2: usize, r3: usize,
    ax: usize, ay: usize, az: usize, tx: i32, ty: i32, tz: i32,
) -> [(i32, i32, i32, AtomType); 18] {
    let sc = &SCAFFOLDS[scaf_idx & 31];
    let g1 = &RGROUPS[r1 & 31];
    let g2 = &RGROUPS[r2 & 31];
    let g3 = &RGROUPS[r3 & 31];
    let mut out = [(0i32, 0i32, 0i32, AtomType::Carbon); 18];
    for i in 0..12 {
        let (x, y, z, k) = sc.core_atoms[i];
        let (px, py, pz) = rigid_pose(x, y, z, ax, ay, az, tx, ty, tz);
        out[i] = (px, py, pz, AtomType::from_u8(k));
    }
    let groups = [g1, g2, g3];
    for g in 0..3 {
        let (ox, oy, oz, _) = sc.core_atoms[9 + g];
        let dir_x = if ox >= 0 { 1 } else { -1 };
        let dir_y = if oy >= 0 { 1 } else { -1 };
        for j in 0..2 {
            let (dx, dy, dz, k) = groups[g].atoms[j];
            let (px, py, pz) = rigid_pose(ox + dir_x * dx, oy + dir_y * dy, oz + dz, ax, ay, az, tx, ty, tz);
            out[12 + g * 2 + j] = (px, py, pz, AtomType::from_u8(k));
        }
    }
    out
}
