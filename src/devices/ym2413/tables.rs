//! Fixed logarithmic operator tables, generated once from closed-form math.
//! LOG_SIN[i] = round(-log2(sin((i+0.5)*pi/512))*256), i=0..255.
//! EXP_NEG[i] = round(2048*2^(-i/256)), i=0..255.
//! Source constants ensure identical PCM on every target, without runtime libm.

pub(super) const MULTIPLE_X2: [u32; 16] =
    [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];

/// Measured 210-entry AM pattern, each entry held 64 native samples.
/// At the wrap, 8 leading zeros join 7 trailing zeros: bottom dwell is 15.
pub(super) fn amplitude_lfo(counter: u32) -> u8 {
    let index = (counter / 64) % 210;
    match index {
        0..=103 => (index / 8) as u8,
        104..=106 => 13,
        107..=202 => 12 - ((index - 107) / 8) as u8,
        _ => 0,
    }
}

/// PM is half a F-number LSB. The eight phase steps approximate +/-14 cents.
pub(super) fn pitch_lfo(fnum: u16, step: u8) -> i32 {
    let peak = i32::from(fnum >> 6);
    match step & 7 {
        0 | 4 => 0,
        1 | 3 => peak / 2,
        2 => peak,
        5 | 7 => -(peak / 2),
        _ => -peak,
    }
}

/// Key-scale level in 0.375-dB envelope units. The upper F-number nibble
/// selects the measured logarithmic note curve. KSL1/2/3 are 1.5/3/6 dB/oct.
pub(super) fn key_level_scale(fnum: u16, block: u8, ksl: u8) -> u16 {
    const CURVE_EG: [u16; 16] = [
        0, 48, 64, 74, 80, 86, 90, 94, 96, 100, 102, 104, 106, 108, 110, 112,
    ];
    if ksl == 0 {
        return 0;
    }
    CURVE_EG[usize::from(fnum >> 5)].saturating_sub(u16::from(7 - block) * 16) >> (3 - ksl)
}

/// Logarithmic sine/exp operator; half-sine suppresses the negative half.
/// Envelope levels 124..127 are physically beyond the audible EG range.
pub(super) fn operator(phase: u16, attenuation: u16, half_sine: bool) -> i32 {
    let phase = usize::from(phase & 1023);
    let negative = phase & 512 != 0;
    if half_sine && negative {
        return 0;
    }
    let quadrant = if phase & 256 == 0 {
        phase & 255
    } else {
        255 - (phase & 255)
    };
    let total = u32::from(LOG_SIN[quadrant]) + u32::from(attenuation.min(127)) * 16;
    let shift = total >> 8;
    let amplitude = i32::from(EXP_NEG[(total & 255) as usize]) >> shift.min(31);
    if negative { -amplitude } else { amplitude }
}

pub(super) const LOG_SIN: [u16; 256] = [
    2137, 1731, 1543, 1419, 1326, 1252, 1190, 1137, 1091, 1050, 1013, 979, 949, 920, 894, 869, 846,
    825, 804, 785, 767, 749, 732, 717, 701, 687, 672, 659, 646, 633, 621, 609, 598, 587, 576, 566,
    556, 546, 536, 527, 518, 509, 501, 492, 484, 476, 468, 461, 453, 446, 439, 432, 425, 418, 411,
    405, 399, 392, 386, 380, 375, 369, 363, 358, 352, 347, 341, 336, 331, 326, 321, 316, 311, 307,
    302, 297, 293, 289, 284, 280, 276, 271, 267, 263, 259, 255, 251, 248, 244, 240, 236, 233, 229,
    226, 222, 219, 215, 212, 209, 205, 202, 199, 196, 193, 190, 187, 184, 181, 178, 175, 172, 169,
    167, 164, 161, 159, 156, 153, 151, 148, 146, 143, 141, 138, 136, 134, 131, 129, 127, 125, 122,
    120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96, 94, 92, 91, 89, 87, 85, 83, 82,
    80, 78, 77, 75, 74, 72, 70, 69, 67, 66, 64, 63, 62, 60, 59, 57, 56, 55, 53, 52, 51, 49, 48, 47,
    46, 45, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 23,
    22, 21, 20, 20, 19, 18, 17, 17, 16, 15, 15, 14, 13, 13, 12, 12, 11, 10, 10, 9, 9, 8, 8, 7, 7,
    7, 6, 6, 5, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0,
];

pub(super) const EXP_NEG: [u16; 256] = [
    2048, 2042, 2037, 2031, 2026, 2020, 2015, 2010, 2004, 1999, 1993, 1988, 1983, 1977, 1972, 1966,
    1961, 1956, 1951, 1945, 1940, 1935, 1930, 1924, 1919, 1914, 1909, 1904, 1898, 1893, 1888, 1883,
    1878, 1873, 1868, 1863, 1858, 1853, 1848, 1843, 1838, 1833, 1828, 1823, 1818, 1813, 1808, 1803,
    1798, 1794, 1789, 1784, 1779, 1774, 1769, 1765, 1760, 1755, 1750, 1746, 1741, 1736, 1732, 1727,
    1722, 1717, 1713, 1708, 1704, 1699, 1694, 1690, 1685, 1681, 1676, 1672, 1667, 1663, 1658, 1654,
    1649, 1645, 1640, 1636, 1631, 1627, 1623, 1618, 1614, 1609, 1605, 1601, 1596, 1592, 1588, 1584,
    1579, 1575, 1571, 1566, 1562, 1558, 1554, 1550, 1545, 1541, 1537, 1533, 1529, 1525, 1520, 1516,
    1512, 1508, 1504, 1500, 1496, 1492, 1488, 1484, 1480, 1476, 1472, 1468, 1464, 1460, 1456, 1452,
    1448, 1444, 1440, 1436, 1433, 1429, 1425, 1421, 1417, 1413, 1409, 1406, 1402, 1398, 1394, 1391,
    1387, 1383, 1379, 1376, 1372, 1368, 1364, 1361, 1357, 1353, 1350, 1346, 1342, 1339, 1335, 1332,
    1328, 1324, 1321, 1317, 1314, 1310, 1307, 1303, 1300, 1296, 1292, 1289, 1286, 1282, 1279, 1275,
    1272, 1268, 1265, 1261, 1258, 1255, 1251, 1248, 1244, 1241, 1238, 1234, 1231, 1228, 1224, 1221,
    1218, 1214, 1211, 1208, 1205, 1201, 1198, 1195, 1192, 1188, 1185, 1182, 1179, 1176, 1172, 1169,
    1166, 1163, 1160, 1157, 1154, 1150, 1147, 1144, 1141, 1138, 1135, 1132, 1129, 1126, 1123, 1120,
    1117, 1114, 1111, 1108, 1105, 1102, 1099, 1096, 1093, 1090, 1087, 1084, 1081, 1078, 1075, 1072,
    1069, 1066, 1064, 1061, 1058, 1055, 1052, 1049, 1046, 1044, 1041, 1038, 1035, 1032, 1030, 1027,
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measured_am_cycle_has_exact_dwell_counts_and_period() {
        let mut counts = [0; 14];
        for index in 0..210 {
            counts[usize::from(amplitude_lfo(index * 64))] += 1;
        }
        assert_eq!(counts[0], 15);
        assert_eq!(counts[13], 3);
        assert!(counts[1..13].iter().all(|&count| count == 16));
        for sample in 0..13440 {
            assert_eq!(amplitude_lfo(sample), amplitude_lfo(sample + 13440));
        }
    }
    #[test]
    fn operator_constants_and_symmetries_are_independent_closed_form_checks() {
        assert_eq!((LOG_SIN[0], LOG_SIN[255], EXP_NEG[0]), (2137, 0, 2048));
        assert!(LOG_SIN.windows(2).all(|pair| pair[0] >= pair[1]));
        assert!(EXP_NEG.windows(2).all(|pair| pair[0] >= pair[1]));
        for phase in 0..512 {
            assert_eq!(operator(phase, 0, false), -operator(phase + 512, 0, false));
        }
        for phase in 0..256 {
            assert_eq!(operator(phase, 0, false), operator(511 - phase, 0, false));
        }
        assert_eq!(operator(256, 0, false), 2048);
        assert_eq!(operator(256, 16, false), 1024); // 6.02 dB = one bit.
        assert_eq!(operator(768, 0, true), 0);
    }

    #[test]
    fn key_scale_preserves_hardware_measured_fractional_breakpoints() {
        // andete's measured block7 F-number top-nibble3 has 74 EG steps.
        // Truncating the intermediate 27.75 dB value to integer dB loses two.
        assert_eq!(key_level_scale(3 << 5, 7, 3), 74);
        assert_eq!(key_level_scale(3 << 5, 7, 2), 37);
        assert_eq!(key_level_scale(3 << 5, 7, 1), 18);
        assert_eq!(key_level_scale(3 << 5, 6, 3), 58);
        assert_eq!(key_level_scale(3 << 5, 0, 3), 0);
        assert_eq!(key_level_scale(511, 7, 0), 0);
    }
}
