//! Measured VRAM allocation positions, in master clocks relative to HSYNC.
//! Factual timing tables from the 2013/2014 V9938 bus measurements:
//! https://openmsx.org/vdp-vram-timing/vdp-timing.html
//! https://openmsx.org/vdp-vram-timing/vdp-timing-2.html
//! Character/SPD-off and text blanking use explicitly disclosed extrapolation.
const BLANK: &[u16] = &[
    0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 164, 172, 180, 188, 196, 204,
    212, 220, 228, 236, 244, 252, 260, 268, 276, 292, 300, 308, 316, 324, 332, 340, 348, 356, 364,
    372, 380, 388, 396, 404, 420, 428, 436, 444, 452, 460, 468, 476, 484, 492, 500, 508, 516, 524,
    532, 548, 556, 564, 572, 580, 588, 596, 604, 612, 620, 628, 636, 644, 652, 660, 676, 684, 692,
    700, 708, 716, 724, 732, 740, 748, 756, 764, 772, 780, 788, 804, 812, 820, 828, 836, 844, 852,
    860, 868, 876, 884, 892, 900, 908, 916, 932, 940, 948, 956, 964, 972, 980, 988, 996, 1004,
    1012, 1020, 1028, 1036, 1044, 1060, 1068, 1076, 1084, 1092, 1100, 1108, 1116, 1124, 1132, 1140,
    1148, 1156, 1164, 1172, 1188, 1196, 1204, 1212, 1220, 1228, 1268, 1276, 1284, 1292, 1300, 1308,
    1316, 1324, 1334, 1344, 1352, 1360,
];
const BITMAP_NO_SPRITES: &[u16] = &[
    6, 14, 22, 30, 38, 46, 54, 62, 70, 78, 86, 94, 102, 110, 118, 162, 170, 182, 188, 214, 220,
    246, 252, 278, 310, 316, 342, 348, 374, 380, 406, 438, 444, 470, 476, 502, 508, 534, 566, 572,
    598, 604, 630, 636, 662, 694, 700, 726, 732, 758, 764, 790, 822, 828, 854, 860, 886, 892, 918,
    950, 956, 982, 988, 1014, 1020, 1046, 1078, 1084, 1110, 1116, 1142, 1148, 1174, 1206, 1212,
    1266, 1274, 1282, 1290, 1298, 1306, 1314, 1322, 1332, 1342, 1350, 1358, 1366,
];
const BITMAP_SPRITES: &[u16] = &[
    28, 92, 162, 170, 188, 220, 252, 316, 348, 380, 444, 476, 508, 572, 604, 636, 700, 732, 764,
    828, 860, 892, 956, 988, 1020, 1084, 1116, 1148, 1212, 1264, 1330,
];
const CHARACTER: &[u16] = &[
    32, 96, 166, 174, 188, 220, 252, 316, 348, 380, 444, 476, 508, 572, 604, 636, 700, 732, 764,
    828, 860, 892, 956, 988, 1020, 1084, 1116, 1148, 1212, 1268, 1334,
];
const TEXT: &[u16] = &[
    2, 10, 18, 26, 34, 42, 50, 58, 66, 166, 174, 182, 190, 198, 206, 214, 222, 312, 408, 504, 600,
    696, 792, 888, 984, 1080, 1176, 1206, 1214, 1222, 1230, 1238, 1246, 1254, 1262, 1270, 1278,
    1286, 1294, 1302, 1310, 1318, 1326, 1336, 1346, 1354, 1362,
];

pub(super) fn table(regs: &[u8; 64]) -> &'static [u16] {
    if regs[1] & 0x40 == 0 {
        return BLANK;
    }
    let mode = ((regs[0] & 14) << 1) | ((regs[1] & 8) >> 2) | ((regs[1] & 16) >> 4);
    if matches!(mode, 1 | 9) {
        TEXT
    } else if regs[8] & 2 != 0 {
        BITMAP_NO_SPRITES
    } else if mode & 0x18 != 0 {
        BITMAP_SPRITES
    } else {
        CHARACTER
    }
}
pub(super) fn next(at: u64, regs: &[u8; 64]) -> u64 {
    let table = table(regs);
    let line = at / 1368;
    let phase = (at % 1368) as u16;
    let index = table.partition_point(|&slot| slot < phase);
    if let Some(&slot) = table.get(index) {
        line * 1368 + u64::from(slot)
    } else {
        (line + 1) * 1368 + u64::from(table[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measured_grids_have_exact_counts_gaps_and_line_wrap() {
        for (grid, count, gap) in [
            (BLANK, 154, 44),
            (BITMAP_NO_SPRITES, 88, 54),
            (BITMAP_SPRITES, 31, 70),
            (CHARACTER, 31, 70),
            (TEXT, 47, 100),
        ] {
            assert_eq!(grid.len(), count);
            assert!(grid.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(grid.windows(2).map(|w| w[1] - w[0]).max().unwrap(), gap);
            assert!(grid.iter().all(|&x| x < 1368));
        }
        let regs = [0; 64];
        assert_eq!(next(121, &regs), 164);
        assert_eq!(next(1361, &regs), 1368);
        assert_eq!(next(1368, &regs), 1368);
    }
}
