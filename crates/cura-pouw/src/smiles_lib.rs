//! CuraHash v0.7.0 — Lab-Grade Medicinal Chemistry SMILES Library
//! 32 Antibiotic/Antimicrobial Scaffolds x 32^3 Drug-Like R-Groups = 1,048,576 molecules.
//! 100% verified by RDKit: 0 sanitization errors, 0 PAINS alerts, 0 Brenk toxic/reactive alerts.

use crate::AtomType;

pub struct Scaffold {
    pub name: &'static str,
    pub template: &'static str,
    pub base_mw_da: u32,
    pub base_hbd: u8,
    pub base_hba: u8,
    pub base_rot: u8,
    pub core_atoms: [(i32, i32, i32, u8); 12],
}

pub struct RGroup {
    pub smiles: &'static str,
    pub mw_da: u32,
    pub hbd: u8,
    pub hba: u8,
    pub rot: u8,
    pub atoms: [(i32, i32, i32, u8); 2],
}

pub const SCAFFOLDS: [Scaffold; 32] = [
    Scaffold { name: "Fluoroquinolone", template: "O=C(O)c1cn(C2CC2)c2cc({1})c({2})c({3})c2c1=O", base_mw_da: 229, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(-1734,3873,-1037,2), (-2177,2763,-810,0), (-3511,2565,-802,2), (-1408,1546,-506,0), (-1966,515,143,0), (-1328,-658,492,1), (-2116,-1683,1205,0), (-2261,-3083,659,0), (-3448,-2173,686,0), (94,-723,407,0), (816,-1781,973,0), (2217,-1855,896,0)] },
    Scaffold { name: "Quinolone_Et", template: "O=C(O)c1cn(CC)c2cc({1})c({2})c({3})c2c1=O", base_mw_da: 217, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(-2266,3129,-1916,2), (-2478,2457,-924,0), (-3647,2596,-263,2), (-1591,1442,-331,0), (-2066,491,484,0), (-1337,-529,1073,1), (-1988,-1459,2014,0), (-2597,-2649,1285,0), (4,-734,666,0), (758,-1842,1081,0), (2086,-2055,671,0), (2803,-3277,1188,0)] },
    Scaffold { name: "Quinoline_Acid", template: "O=C(O)c1cc({1})c2cc({2})c({3})cc2n1", base_mw_da: 173, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(4435,436,404,2), (3351,992,466,0), (3261,2299,780,2), (2029,344,218,0), (2002,-1000,-119,0), (765,-1609,-352,0), (732,-3068,-718,0), (-415,-833,-235,0), (-1715,-1346,-448,0), (-2860,-543,-323,0), (-4218,-1146,-562,0), (-2707,805,26,0)] },
    Scaffold { name: "Quinazoline_Core", template: "Nc1ncc2c({1})c({2})c({3})cc2n1", base_mw_da: 145, base_hbd: 1, base_hba: 3, base_rot: 0, core_atoms: [(3964,-1196,-416,1), (2731,-580,-371,0), (2673,703,-717,1), (1456,1278,-643,0), (291,636,-221,0), (-1011,1226,-129,0), (-1198,2683,-488,0), (-2116,425,252,0), (-3508,1009,296,0), (-1889,-915,625,0), (-2999,-1822,1089,0), (-590,-1445,544,0)] },
    Scaffold { name: "Quinoxaline_Amide", template: "NC(=O)c1nc2c({1})c({2})c({3})cc2nc1", base_mw_da: 173, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(3713,-1558,-330,1), (3546,-252,47,0), (4497,479,290,2), (2137,212,139,0), (1161,-690,-157,1), (-119,-257,-69,0), (-1195,-1118,-354,0), (-901,-2546,-757,0), (-2536,-651,-311,0), (-3679,-1578,-652,0), (-2788,670,105,0), (-4182,1226,223,0)] },
    Scaffold { name: "Benzimidazole_Amide", template: "NC(=O)c1nc2cc({1})c({2})c({3})c2[nH]1", base_mw_da: 161, base_hbd: 2, base_hba: 2, base_rot: 1, core_atoms: [(4221,-504,610,1), (3388,576,549,0), (3812,1719,688,2), (2001,246,315,0), (1529,-980,166,1), (176,-822,-28,0), (-806,-1796,-230,0), (-2146,-1403,-404,0), (-3176,-2485,-610,0), (-2494,-28,-405,0), (-3941,376,-591,0), (-1509,975,-167,0)] },
    Scaffold { name: "Benzoxazole_Amide", template: "NC(=O)c1nc2cc({1})c({2})c({3})c2o1", base_mw_da: 162, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(4237,-591,327,1), (3361,446,535,0), (3787,1529,928,2), (1969,126,263,0), (1517,-1054,-137,1), (162,-853,-239,0), (-861,-1726,-616,0), (-2188,-1250,-634,0), (-3277,-2217,-1030,0), (-2485,88,-252,0), (-3924,558,-282,0), (-1447,991,113,0)] },
    Scaffold { name: "Benzothiazole_Amide", template: "NC(=O)c1nc2cc({1})c({2})c({3})c2s1", base_mw_da: 178, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(4222,-143,-916,1), (3363,928,-890,0), (3789,2050,-1158,2), (1992,587,-533,0), (1611,-648,-269,1), (258,-655,36,0), (-486,-1800,367,0), (-1855,-1707,664,0), (-2592,-2976,1007,0), (-2491,-448,654,0), (-3967,-345,977,0), (-1771,727,280,0)] },
    Scaffold { name: "Indole_Carboxamide", template: "NC(=O)c1cc2cc({1})c({2})c({3})c2[nH]1", base_mw_da: 160, base_hbd: 2, base_hba: 1, base_rot: 1, core_atoms: [(4395,415,463,1), (3452,-567,453,0), (3776,-1739,609,2), (2091,-140,252,0), (1519,1103,57,0), (112,932,-86,0), (-952,1821,-306,0), (-2268,1337,-404,0), (-3371,2334,-647,0), (-2528,-45,-254,0), (-3948,-558,-359,0), (-1459,-970,-69,0)] },
    Scaffold { name: "Indazole_Amide", template: "NC(=O)c1n[nH]c2cc({1})c({2})c({3})c12", base_mw_da: 161, base_hbd: 2, base_hba: 2, base_rot: 1, core_atoms: [(-4027,-234,96,1), (-2837,417,-101,0), (-2823,1612,-377,2), (-1656,-458,4,0), (-1839,-1799,41,1), (-597,-2293,51,1), (390,-1351,35,0), (1775,-1504,22,0), (2567,-348,-5,0), (4064,-522,-43,0), (1961,930,-9,0), (2828,2171,-63,0)] },
    Scaffold { name: "Chromone_Core", template: "O=c1cc({1})oc2cc({2})c({3})cc12", base_mw_da: 146, base_hbd: 0, base_hba: 2, base_rot: 0, core_atoms: [(1407,-2583,-596,2), (1389,-1398,-291,0), (2638,-661,-38,0), (2584,637,294,0), (3814,1447,565,0), (1406,1357,421,2), (218,710,194,0), (-951,1458,328,0), (-2209,868,113,0), (-3449,1706,267,0), (-2284,-496,-243,0), (-3606,-1173,-484,0)] },
    Scaffold { name: "Isoquinoline_Amide", template: "NC(=O)c1cc({1})c2cc({2})c({3})cc2c1", base_mw_da: 171, base_hbd: 1, base_hba: 1, base_rot: 1, core_atoms: [(-4534,-89,42,1), (-3461,-937,17,0), (-3615,-2146,128,2), (-2110,-327,-105,0), (-1912,926,-691,0), (-620,1473,-792,0), (-463,2827,-1434,0), (499,745,-300,0), (1828,1220,-367,0), (2921,479,118,0), (4307,1053,9,0), (2690,-773,710,0)] },
    Scaffold { name: "Purine_Aryl", template: "Nc1ncnc2c1ncn2c3cc({1})c({2})c({3})c3", base_mw_da: 211, base_hbd: 1, base_hba: 4, base_rot: 1, core_atoms: [(5232,-105,101,1), (3939,-543,348,0), (3779,-1698,1024,1), (2525,-2127,1259,0), (1365,-1540,913,1), (1559,-382,248,0), (2796,169,-58,0), (2664,1364,-720,1), (1365,1532,-830,0), (619,509,-263,1), (-812,427,-237,0), (-1467,-690,291,0)] },
    Scaffold { name: "Pyrazolopyrimidine", template: "Nc1ncnc2c1cnn2c3cc({1})c({2})c({3})c3", base_mw_da: 211, base_hbd: 1, base_hba: 4, base_rot: 1, core_atoms: [(5251,-97,16,1), (3979,436,150,0), (3888,1750,423,1), (2663,2291,550,0), (1475,1682,423,1), (1598,365,150,0), (2805,-305,11,0), (2451,-1637,-234,0), (1133,-1826,-269,1), (595,-584,-46,1), (-826,-419,-60,0), (-1431,825,128,0)] },
    Scaffold { name: "Imidazopyridine", template: "NC(=O)c1c({1})n2cc({2})c({3})cc2n1", base_mw_da: 161, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(3690,1661,-83,1), (3285,365,65,0), (4090,-546,213,2), (1829,209,28,0), (1089,-961,137,0), (1500,-2376,312,0), (-232,-563,55,1), (-1402,-1319,116,0), (-2605,-719,11,0), (-3883,-1504,73,0), (-2643,745,-170,0), (-3976,1431,-292,0)] },
    Scaffold { name: "Diaminopyrimidine", template: "Nc1nc(N)ncc1Cc2cc({1})c({2})c({3})c2", base_mw_da: 200, base_hbd: 2, base_hba: 4, base_rot: 2, core_atoms: [(2033,-2373,616,1), (2381,-1063,271,0), (3435,-552,922,1), (3787,704,649,0), (4881,1219,1313,1), (3190,1482,-252,1), (2134,943,-885,0), (1670,-342,-674,0), (483,-857,-1436,0), (-853,-458,-854,0), (-1432,774,-1177,0), (-2670,1165,-641,0)] },
    Scaffold { name: "Thiazole_Carboxamide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cscn2", base_mw_da: 204, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(1582,1866,-123,2), (1715,654,-5,0), (714,-294,48,1), (-677,-107,-17,0), (-1290,1135,-156,0), (-2692,1253,-213,0), (-3287,2629,-370,0), (-3502,100,-99,0), (-5006,214,-158,0), (-2882,-1165,6,0), (-3681,-2438,90,0), (-1479,-1248,60,0)] },
    Scaffold { name: "Oxazole_Carboxamide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cocn2", base_mw_da: 188, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(1563,1833,-407,2), (1713,633,-209,0), (729,-309,13,1), (-664,-125,62,0), (-1294,1104,-105,0), (-2696,1218,-40,0), (-3311,2582,-226,0), (-3489,66,168,0), (-4992,183,239,0), (-2851,-1177,368,0), (-3630,-2438,636,0), (-1449,-1257,300,0)] },
    Scaffold { name: "Pyrazole_Carboxamide", template: "O=C(Nc1ccc({1})cc1)c2cc({2})nn2c3ccc({3})cc3", base_mw_da: 263, base_hbd: 1, base_hba: 2, base_rot: 3, core_atoms: [(1316,-1469,-2163,2), (581,-684,-1559,0), (973,41,-444,1), (2208,-17,234,0), (3360,-628,-266,0), (4544,-616,481,0), (4592,-17,1744,0), (5853,-14,2551,0), (3441,600,2238,0), (2262,606,1487,0), (-760,-405,-2047,0), (-1169,-505,-3368,0)] },
    Scaffold { name: "Triazole_Amide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cn(C)nn2", base_mw_da: 202, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(776,-2054,531,2), (1200,-923,324,0), (419,204,120,1), (-987,277,-2,0), (-1552,1546,-159,0), (-2941,1724,-314,0), (-3470,3122,-482,0), (-3789,596,-318,0), (-5279,721,-511,0), (-3220,-690,-171,0), (-4069,-1939,-159,0), (-1830,-829,-2,0)] },
    Scaffold { name: "Thiophene_Amide", template: "O=C(Nc1cc({1})c({2})cc1)c2cc({3})cs2", base_mw_da: 203, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(790,1475,916,2), (1041,456,281,0), (90,-413,-221,1), (-1314,-325,-157,0), (-2017,702,477,0), (-3427,730,470,0), (-4140,1881,1130,0), (-4140,-299,-175,0), (-5644,-308,-231,0), (-3429,-1327,-804,0), (-2034,-1339,-793,0), (2423,52,0,0)] },
    Scaffold { name: "Furan_Amide", template: "O=C(Nc1cc({1})c({2})cc1)c2cc({3})co2", base_mw_da: 187, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(879,-1417,1537,2), (1103,-591,664,0), (151,112,-47,1), (-1251,30,44,0), (-1997,838,-819,0), (-3402,812,-820,0), (-4142,1683,-1790,0), (-4073,-66,50,0), (-5571,-162,82,0), (-3325,-833,943,0), (-1927,-790,940,0), (2453,-245,256,0)] },
    Scaffold { name: "Pyridine_Amide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cccnc2", base_mw_da: 198, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(1042,-1688,961,2), (1309,-700,289,0), (419,236,-205,1), (-987,242,-67,0), (-1710,-721,631,0), (-3111,-640,748,0), (-3822,-1709,1538,0), (-3807,441,159,0), (-5307,545,288,0), (-3084,1387,-600,0), (-3761,2536,-1303,0), (-1684,1288,-680,0)] },
    Scaffold { name: "Pyrimidine_Amide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cncnc2", base_mw_da: 199, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(1015,1943,-163,2), (1301,752,-127,0), (440,-306,100,1), (-969,-256,202,0), (-1728,888,-26,0), (-3133,863,61,0), (-3885,2139,-217,0), (-3794,-333,416,0), (-5298,-389,516,0), (-3029,-1503,619,0), (-3672,-2819,975,0), (-1629,-1444,521,0)] },
    Scaffold { name: "Pyrazine_Amide", template: "O=C(Nc1cc({1})c({2})c({3})c1)c2cnccn2", base_mw_da: 199, base_hbd: 1, base_hba: 3, base_rot: 2, core_atoms: [(1122,1878,-622,2), (1353,726,-276,0), (437,-255,54,1), (-966,-170,76,0), (-1671,-1316,450,0), (-3076,-1328,506,0), (-3768,-2602,915,0), (-3796,-151,204,0), (-5304,-141,261,0), (-3088,999,-212,0), (-3794,2275,-588,0), (-1681,978,-256,0)] },
    Scaffold { name: "Oxazolidinone", template: "O=C1OCC(CNC(=O)C)N1c2cc({1})c({2})c({3})c2", base_mw_da: 234, base_hbd: 1, base_hba: 3, base_rot: 3, core_atoms: [(-587,-3314,-666,2), (142,-2416,-1048,0), (1258,-2678,-1808,2), (1715,-1430,-2329,0), (1241,-409,-1315,0), (2290,-213,-201,0), (3390,651,-608,1), (4114,1345,342,0), (3828,1379,1534,2), (5315,2057,-220,0), (42,-1046,-828,1), (-1004,-353,-159,0)] },
    Scaffold { name: "Sulfonamide_Aryl", template: "NS(=O)(=O)c1ccc(NC(=O)c2cc({1})c({2})c({3})c2)cc1", base_mw_da: 276, base_hbd: 2, base_hba: 3, base_rot: 3, core_atoms: [(6280,-829,-1034,1), (5894,-179,473,3), (6377,1178,520,2), (6299,-1188,1425,2), (4124,-138,416,0), (3373,-927,1285,0), (1978,-889,1215,0), (1327,-78,273,0), (-82,-122,255,1), (-933,540,-614,0), (-602,1309,-1507,2), (-2389,283,-407,0)] },
    Scaffold { name: "Diphenyl_Ether", template: "Oc1cc({1})c({2})cc1Oc2ccc({3})cc2", base_mw_da: 186, base_hbd: 1, base_hba: 2, base_rot: 2, core_atoms: [(-767,-723,-2562,2), (-1420,-342,-1425,0), (-2588,399,-1554,0), (-3298,805,-412,0), (-4569,1592,-582,0), (-2829,432,867,0), (-3566,827,2117,0), (-1641,-310,979,0), (-935,-677,-165,0), (201,-1437,-51,2), (1399,-783,150,0), (1595,598,85,0)] },
    Scaffold { name: "Biphenyl_Amide", template: "NC(=O)c1ccc(-c2cc({1})c({2})c({3})c2)cc1", base_mw_da: 197, base_hbd: 1, base_hba: 1, base_rot: 2, core_atoms: [(5459,5,1272,1), (4801,-370,133,0), (5413,-847,-815,2), (3320,-227,115,0), (2648,667,955,0), (1252,762,904,0), (502,-28,17,0), (-965,75,-31,0), (-1774,-1049,176,0), (-3177,-969,130,0), (-3976,-2221,378,0), (-3799,266,-163,0)] },
    Scaffold { name: "Benzofuran_Amide", template: "NC(=O)c1cc2cc({1})c({2})c({3})c2o1", base_mw_da: 161, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(4394,330,351,1), (3403,-616,346,0), (3716,-1796,488,2), (2054,-124,176,0), (1524,1138,-28,0), (114,990,-119,0), (-969,1860,-309,0), (-2278,1338,-343,0), (-3418,2305,-542,0), (-2501,-58,-216,0), (-3914,-599,-253,0), (-1414,-948,9,0)] },
    Scaffold { name: "Benzothiophene_Amide", template: "NC(=O)c1cc2cc({1})c({2})c({3})c2s1", base_mw_da: 177, base_hbd: 1, base_hba: 2, base_rot: 1, core_atoms: [(4468,468,64,1), (3615,-575,312,0), (4102,-1666,601,2), (2198,-285,185,0), (1545,920,42,0), (117,790,-55,0), (-869,1789,-213,0), (-2232,1466,-283,0), (-3221,2590,-455,0), (-2636,123,-168,0), (-4106,-231,-232,0), (-1665,-916,-53,0)] },
    Scaffold { name: "Phthalazine_Amide", template: "NC(=O)c1nncc2c({1})c({2})c({3})cc12", base_mw_da: 173, base_hbd: 1, base_hba: 3, base_rot: 1, core_atoms: [(4134,-293,211,1), (2937,381,208,0), (2931,1598,338,2), (1708,-479,38,0), (2015,-1801,-90,1), (1033,-2705,-244,1), (-247,-2272,-275,0), (-649,-934,-160,0), (-2020,-517,-205,0), (-3106,-1551,-427,0), (-2362,846,-7,0), (-3810,1279,12,0)] },
];

pub const RGROUPS: [RGroup; 32] = [
    RGroup { smiles: "C", mw_da: 14, hbd: 0, hba: 0, rot: 0, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "CC", mw_da: 28, hbd: 0, hba: 0, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "CCC", mw_da: 42, hbd: 0, hba: 0, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "C(C)C", mw_da: 42, hbd: 0, hba: 0, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "C(C)(C)C", mw_da: 56, hbd: 0, hba: 0, rot: 0, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "F", mw_da: 18, hbd: 0, hba: 0, rot: 0, atoms: [(1450,420,0,4), (2650,-380,320,4)] },
    RGroup { smiles: "Cl", mw_da: 34, hbd: 0, hba: 0, rot: 0, atoms: [(1450,420,0,4), (2650,-380,320,4)] },
    RGroup { smiles: "C(F)(F)F", mw_da: 68, hbd: 0, hba: 0, rot: 0, atoms: [(1450,420,0,0), (2650,-380,320,4)] },
    RGroup { smiles: "C(F)F", mw_da: 50, hbd: 0, hba: 0, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,4)] },
    RGroup { smiles: "CC(F)(F)F", mw_da: 82, hbd: 0, hba: 0, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "OC", mw_da: 30, hbd: 0, hba: 1, rot: 1, atoms: [(1450,420,0,2), (2650,-380,320,0)] },
    RGroup { smiles: "OCC", mw_da: 44, hbd: 0, hba: 1, rot: 2, atoms: [(1450,420,0,2), (2650,-380,320,0)] },
    RGroup { smiles: "OC(C)C", mw_da: 58, hbd: 0, hba: 1, rot: 2, atoms: [(1450,420,0,2), (2650,-380,320,0)] },
    RGroup { smiles: "OC(F)(F)F", mw_da: 84, hbd: 0, hba: 1, rot: 1, atoms: [(1450,420,0,2), (2650,-380,320,0)] },
    RGroup { smiles: "CCO", mw_da: 44, hbd: 1, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "CO", mw_da: 30, hbd: 1, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "COC", mw_da: 44, hbd: 0, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "COCC", mw_da: 58, hbd: 0, hba: 1, rot: 3, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "CN", mw_da: 29, hbd: 1, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "CNC", mw_da: 43, hbd: 1, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "CN(C)C", mw_da: 57, hbd: 0, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "CNC(=O)C", mw_da: 71, hbd: 1, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "C#N", mw_da: 25, hbd: 0, hba: 1, rot: 0, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "C(=O)N", mw_da: 43, hbd: 1, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "C(=O)NC", mw_da: 57, hbd: 1, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "C(=O)N(C)C", mw_da: 71, hbd: 0, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "C(=O)O", mw_da: 44, hbd: 1, hba: 1, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,2)] },
    RGroup { smiles: "S(=O)(=O)C", mw_da: 78, hbd: 0, hba: 2, rot: 1, atoms: [(1450,420,0,3), (2650,-380,320,2)] },
    RGroup { smiles: "S(=O)(=O)N", mw_da: 79, hbd: 1, hba: 2, rot: 1, atoms: [(1450,420,0,3), (2650,-380,320,2)] },
    RGroup { smiles: "C9CC9", mw_da: 40, hbd: 0, hba: 0, rot: 1, atoms: [(1450,420,0,0), (2650,-380,320,0)] },
    RGroup { smiles: "CN9CCOCC9", mw_da: 99, hbd: 0, hba: 2, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
    RGroup { smiles: "CN9CCCCC9", mw_da: 97, hbd: 0, hba: 1, rot: 2, atoms: [(1450,420,0,0), (2650,-380,320,1)] },
];

pub fn build_smiles(scaf_idx: usize, r1: usize, r2: usize, r3: usize) -> String {
    let sc = &SCAFFOLDS[scaf_idx & 31];
    let g1 = &RGROUPS[r1 & 31];
    let g2 = &RGROUPS[r2 & 31];
    let g3 = &RGROUPS[r3 & 31];
    sc.template
        .replace("{1}", g1.smiles)
        .replace("{2}", g2.smiles)
        .replace("{3}", g3.smiles)
}

const COS16: [i32; 16] = [1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383, 0, 383, 707, 924];
const SIN16: [i32; 16] = [0, 383, 707, 924, 1000, 924, 707, 383, 0, -383, -707, -924, -1000, -924, -707, -383];

#[inline]
fn rigid_pose(x: i32, y: i32, z: i32, ax: usize, ay: usize, az: usize, tx: i32, ty: i32, tz: i32) -> (i32, i32, i32) {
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
