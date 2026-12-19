// Maintainer-only vector export. Install @resvg/resvg-js@2.6.2 outside this
// project and pass its node_modules directory. No Node dependency at runtime.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
if (process.argv.length !== 3) throw new Error('Usage: node tools/export-branding.mjs <external-node_modules>');
const rendererRoot = path.resolve(process.argv[2], '@resvg', 'resvg-js');
const require = createRequire(import.meta.url);
if (JSON.parse(fs.readFileSync(path.join(rendererRoot, 'package.json'))).version !== '2.6.2') {
  throw new Error('Use the pinned @resvg/resvg-js 2.6.2 vector exporter');
}
const { Resvg } = require(rendererRoot);
const brand = path.join(root, 'crates/msx-desktop/assets/branding');
const installer = path.join(root, 'packaging/windows/assets');
fs.mkdirSync(installer, { recursive: true });
const original = fs.readFileSync(path.join(brand, 'MSX-Logo.svg'), 'utf8');
const wordmark = original.match(/<path\b[^>]*\bd="([^"]+)"/s)?.[1];
if (!wordmark) throw new Error('Original MSX wordmark path missing');
const logo = (transform) => `<path fill="#f6f8fc" transform="${transform}" d="${wordmark}"/>`;
const fontFiles = ['segoeui.ttf', 'seguisb.ttf'].map(n => path.join(process.env.WINDIR ?? 'C:/Windows', 'Fonts', n));
if (fontFiles.some(n => !fs.existsSync(n))) throw new Error('Windows Segoe UI fonts are required for asset export');
const font = { fontFiles, loadSystemFonts: false, defaultFontFamily: 'Segoe UI' };

const icon = (small = false) => `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
<defs><linearGradient id="case" x2=".7" y2="1"><stop stop-color="#30485e"/><stop offset="1" stop-color="#0b121c"/></linearGradient>
<linearGradient id="edge" x2="1" y2="1"><stop stop-color="#7891a8" stop-opacity=".65"/><stop offset="1" stop-color="#36485c" stop-opacity=".25"/></linearGradient></defs>
<rect x="9" y="9" width="238" height="238" rx="49" fill="url(#case)"/>
<rect x="10" y="10" width="236" height="236" rx="48" fill="none" stroke="url(#edge)" stroke-width="2"/>
<rect x="19" y="19" width="218" height="218" rx="40" fill="#101923" fill-opacity=".72"/>
<rect x="43" y="52" width="47" height="6" rx="3" fill="#ed6259"/>
${logo(small ? 'translate(7 70) scale(.473)' : 'translate(14 72) scale(.445)')}
${small ? '' : '<text x="44" y="194" font-family="Segoe UI" font-size="15" font-weight="600" letter-spacing="3" fill="#9eb3c8">STUDIO</text><text x="187" y="194" font-family="Segoe UI" font-size="21" font-weight="600" fill="#e8edf3">2+</text>'}
</svg>`;

const keys = Array.from({length: 4}, (_, row) => Array.from({length: 12}, (_, col) =>
  `<rect x="${81 + col * 26}" y="${788 + row * 26}" width="21" height="19" rx="3" fill="#294052" stroke="#547087" stroke-opacity=".55"/>`).join('')).join('');
const sidebar = `<svg xmlns="http://www.w3.org/2000/svg" width="656" height="1256" viewBox="0 0 656 1256">
<defs><linearGradient id="bg" x2=".7" y2="1"><stop stop-color="#0d151f"/><stop offset="1" stop-color="#213c53"/></linearGradient>
<radialGradient id="glow"><stop stop-color="#537b9f" stop-opacity=".22"/><stop offset="1" stop-color="#537b9f" stop-opacity="0"/></radialGradient></defs>
<path fill="url(#bg)" d="M0 0H656V1256H0Z"/>
<ellipse cx="430" cy="830" rx="470" ry="480" fill="url(#glow)"/>
<path d="M64 70H116" stroke="#ef6a61" stroke-width="7" stroke-linecap="round"/>
${logo('translate(31 155) scale(1.16)')}
<text x="64" y="452" font-family="Segoe UI" font-size="49" font-weight="600" letter-spacing="11" fill="#f0f4f9">STUDIO</text>
<text x="66" y="515" font-family="Segoe UI" font-size="34" letter-spacing="2" fill="#b0c0d0">SONY HB-F1XV</text>
<text x="66" y="562" font-family="Segoe UI" font-size="29" letter-spacing="1.5" fill="#91a8bc">MSX · MSX2 · MSX2+</text>
<rect x="55" y="710" width="546" height="306" rx="22" fill="#162633" stroke="#587289" stroke-width="2"/>
<path d="M78 765H578" stroke="#3c556a" stroke-width="2"/>
<circle cx="85" cy="742" r="5" fill="#ef6a61"/>
<text x="105" y="749" font-family="Segoe UI" font-size="18" font-weight="600" letter-spacing="2" fill="#bdcbd7">HB-F1XV</text>
${keys}
<rect x="134" y="897" width="184" height="19" rx="3" fill="#294052" stroke="#547087" stroke-opacity=".55"/>
<rect x="425" y="786" width="146" height="125" rx="8" fill="#0a131d" stroke="#415f77"/>
<rect x="439" y="807" width="118" height="7" rx="2" fill="#03080e"/>
<rect x="530" y="851" width="26" height="9" rx="2" fill="#3c566c"/>
<circle cx="444" cy="854" r="3" fill="#e5a34b"/>
<text x="439" y="888" font-family="Segoe UI" font-size="12" letter-spacing="1.3" fill="#7893a8">3.5 / FLOPPY</text>
<path d="M82 969H575" stroke="#365167"/>
<path d="M64 1177H592" stroke="#506a80" stroke-opacity=".55"/>
<text x="64" y="1220" font-family="Segoe UI" font-size="31" letter-spacing="3" fill="#a1b5c7">MSX2+ EMULATION</text>
</svg>`;

function png(svg, width) {
  return new Resvg(svg, {font, fitTo: {mode: 'width', value: width}}).render().asPng();
}
fs.writeFileSync(path.join(brand, 'msx-studio.svg'), icon());
fs.writeFileSync(path.join(brand, 'msx-studio-256.png'), png(icon(), 256));
fs.writeFileSync(path.join(installer, 'sidebar.svg'), sidebar);
fs.writeFileSync(path.join(installer, 'sidebar.png'), png(sidebar, 656));

const sizes = [16, 24, 32, 48, 64, 128, 256];
const frames = sizes.map(size => png(icon(size <= 24), size));
const directory = Buffer.alloc(6 + 16 * sizes.length);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(sizes.length, 4);
let offset = directory.length;
for (let i = 0; i < sizes.length; i++) {
  const at = 6 + 16 * i;
  directory[at] = sizes[i] === 256 ? 0 : sizes[i];
  directory[at + 1] = directory[at];
  directory.writeUInt16LE(1, at + 4);
  directory.writeUInt16LE(32, at + 6);
  directory.writeUInt32LE(frames[i].length, at + 8);
  directory.writeUInt32LE(offset, at + 12);
  offset += frames[i].length;
}
fs.writeFileSync(path.join(brand, 'msx-studio.ico'), Buffer.concat([directory, ...frames]));

// ICNS uses big-endian chunk lengths including the header. Render each size
// directly from the vector and retain distinct Retina and single-scale slots.
function chunk(type, bytes) {
  const header = Buffer.alloc(8);
  header.write(type, 0, 'ascii');
  header.writeUInt32BE(bytes.length + header.length, 4);
  return Buffer.concat([header, bytes]);
}
const mac = path.join(root, 'packaging/macos');
fs.mkdirSync(mac, { recursive: true });
const slots = [
  ['icp4', 16], ['ic11', 32], ['icp5', 32], ['ic12', 64],
  ['ic07', 128], ['ic13', 256], ['ic08', 256], ['ic14', 512],
  ['ic09', 512], ['ic10', 1024],
];
const images = slots.map(([type, size]) => chunk(type, png(icon(size <= 32), size)));
fs.writeFileSync(path.join(mac, 'msx-studio.icns'), chunk('icns', Buffer.concat(images)));
console.log('Exported Windows and macOS icons, window icon and installer artwork.');
