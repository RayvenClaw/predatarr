// Writes a .sup file with two display sets (a picture at 1.0 s, cleared at 3.5 s): the same bytes
// as the display set in src/remux/imgsub.rs's tests.
import fs from "node:fs";
const u16 = (n) => Buffer.from([(n >> 8) & 255, n & 255]);
const u24 = (n) => Buffer.from([(n >> 16) & 255, (n >> 8) & 255, n & 255]);
const seg = (pts, type, body) => Buffer.concat([
  Buffer.from("PG"), Buffer.from([(pts >>> 24) & 255, (pts >>> 16) & 255, (pts >>> 8) & 255, pts & 255]),
  Buffer.alloc(4), Buffer.from([type]), u16(body.length), body,
]);
const pcs = (state, objects) => Buffer.concat([
  u16(1920), u16(1080), Buffer.from([0x10, 0, 1, state, 0, 0, objects.length]), ...objects,
]);
const object = Buffer.concat([u16(1), Buffer.from([0, 0]), u16(100), u16(900)]);
const pds = Buffer.from([0, 0, 1, 235, 128, 128, 255, 2, 16, 128, 128, 128]);
const rle = Buffer.from([1, 1, 0, 0x82, 2, 0, 0, 0, 0x04, 0, 0]);
const ods = Buffer.concat([u16(1), Buffer.from([0, 0xc0]), u24(rle.length + 4), u16(4), u16(2), rle]);
const t1 = 90000, t2 = 315000;
fs.writeFileSync("/out/pgs.sup", Buffer.concat([
  seg(t1, 0x16, pcs(0x80, [object])), seg(t1, 0x14, pds), seg(t1, 0x15, ods), seg(t1, 0x80, Buffer.alloc(0)),
  seg(t2, 0x16, pcs(0x80, [])), seg(t2, 0x80, Buffer.alloc(0)),
]));
