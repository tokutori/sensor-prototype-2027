// node --test tests/log.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { mkdtempSync, readFileSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
require('../viewer/log.js');
const { parse, demo } = globalThis.SensorLog;

test('Rust sample → viewer, including clocks, records and partial writes', () => {
  const dir = mkdtempSync(join(tmpdir(), 's27-'));
  try {
    const file = join(dir, 'sample.s27');
    execFileSync('cargo', ['run','--quiet','--locked','--example','sample','--',file]);
    const bytes = readFileSync(file);
    const d = parse(bytes, file);
    assert.equal(d.isDemo, true);
    assert.deepEqual(d.warnings, []);
    assert.equal(d.channels.length, 17);
    assert.equal(d.sync.length, 5);
    assert.equal(d.utcOffsetUs, Date.UTC(2026,11,25)*1000);
    const samples = id => d.channels.find(c=>c.id===id).samples;
    const tsd = samples('tsd20');
    assert.equal(tsd.length, 1000);
    assert.equal(tsd[1].us, 5000);
    assert.equal(tsd.filter(s=>s.raw===20000).length, 2);
    assert.equal(tsd.filter(s=>s.value===50000).length, 2);
    assert.equal(tsd.filter(s=>s.value===null).length, 2);
    assert.equal(samples('mpu6050.ay')[0].value,-250);
    assert.equal(samples('icm45688p.ax')[0].clock,2);
    assert.equal(samples('dps310.temp')[0].value,21);
    assert.equal(samples('as5600')[1].value,3*360/4096);
    assert.equal(parse(bytes.subarray(0,-1)).warnings.length,1);
    bytes.write('S27LOG01');
    assert.equal(parse(bytes).isDemo, false);
    bytes[8+12] = 9;
    assert.throws(()=>parse(bytes));
  } finally {
    rmSync(dir,{recursive:true,force:true});
  }
});

test('USB-only CSV keeps measurement time, sequence and range codes', () => {
  const d = parse(Buffer.from('\ufeffseq,time_us,raw_mm,status\r\n7,5000000000,20000,0\r\n8,5000005000,50000,1\r\n9,5000010000,0,2'));
  assert.equal(d.utcOffsetUs, null);
  assert.equal(d.channels[0].id, 'tsd20');
  assert.deepEqual(d.channels[0].samples.map(s=>[s.us,s.seq,s.value]), [
    [5000000000,7,20000],[5000005000,8,50000],[5000010000,9,null]]);
});

test('firmware USB transcript ignores diagnostics but rejects corrupt samples and restarts', () => {
  const capture = '[boot] S27 Measured, USB only.\n[sd] created LOG00001.S27\n' +
    'seq,time_us,raw_mm,status\n0,1500000,3500,0\n[status] sd=true Hz=[200, 10]\n' +
    '[latest] [3500, 1]\n1,1505000,20000,0\n[stop] SD closed.\n';
  const d = parse(Buffer.from(capture));
  assert.deepEqual(d.channels[0].samples.map(s=>s.raw),[3500,20000]);
  assert.throws(()=>parse(Buffer.from(capture + '2,broken,0,2')));
  assert.throws(()=>parse(Buffer.from(capture + capture)));
});

test('original dashboard CSV and exported CSV', () => {
  const d = parse(Buffer.from('source,channel,seq,time_us,raw,value,unit,status,quality\nMOCK ESP32,距離,1,5000,20000,20000,mm,6,無効'));
  assert.equal(d.isDemo,true);
  assert.equal(d.channels[0].samples[0].raw,20000);
  const roundtrip = parse(Buffer.from('time_us,seq,channel,value,unit,status,raw,name,utc_us,source\n2,0,icm45688p.az,-2,LSB,0,-2,"ICM, Z",1000002,MOCK'));
  assert.equal(roundtrip.channels[0].name,'ICM, Z');
  assert.equal(roundtrip.utcOffsetUs,1000000);
  assert.equal(roundtrip.isDemo,true);
});

test('demo is labelled and malformed input is rejected', () => {
  assert.equal(demo().isDemo, true);
  assert.throws(()=>parse(Buffer.from('abc')));
  assert.throws(()=>parse(Buffer.from('seq,time_us,raw_mm,status\n0,bad,1234,0')));
  assert.throws(()=>parse(Buffer.from('S27LOG01')));
});
