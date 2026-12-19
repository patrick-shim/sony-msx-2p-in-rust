The YM2413 register layout, frequency formula, operator parameters and drum
assignments follow Yamaha's YM2413 Application Manual:
https://map.grauw.nl/resources/sound/yamaha_ym2413.pdf

Measured aliasing, envelope steps, key scaling, LFO behavior and rhythm phase
relationships were cross-checked with andete's hardware research:
https://www.smspower.org/Development/YM2413
https://github.com/andete/ym2413

The selected 19 x 8-byte preset dataset and measured step-pattern descriptions
are from emu2413 v1.7.0 (YM2413 bank, not VRC7 or YMF281B):
https://github.com/digital-sound-antiques/emu2413/blob/01e190e16480cc957ac9895100884aaba39ca2bc/emu2413.c
This dataset is an empirical reconstruction. Chip revisions and other measured
sets differ; the implementation does not claim a verified Yamaha mask-ROM dump.
One factual correction is applied to that dataset: the snare sustain level is
4 (final byte 48h), not the VRC7 value 6 (68h) borrowed by upstream. The published
hardware parameter table distinguishes the two chips explicitly:
https://www.nesdev.org/wiki/User:Ben_Boldt/YM2413_Patches
The MIT notice is retained below. The Rust code is independently structured;
it does not call, compile, embed or depend on a C implementation.

The sine and exponential constants in tables.rs were computed once from the
documented formulas shown there, rounded to the nearest integer. They have no
runtime dependence on libm, host floating point, operating system or sample rate.
No GPL code or GPL precomputed tables were used.

The MIT License (MIT)

Copyright (c) 2001-2019 Mitsutaka Okazaki
Copyright (C) 2026 Mitsutaka Okazaki

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:
The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.
THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
