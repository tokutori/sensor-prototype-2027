const test=require('node:test');
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
require('../viewer/log.js');
require('../viewer/live.js');

test('board encoder to live plots, sync, missing packet and restart',()=>{
  const raw=execFileSync('cargo',['run','--locked','--quiet','--example','live_sample']);
  const packets=[];
  for(let at=0;at<raw.length;){
    const length=12+raw[at+5]*40;
    packets.push(raw.subarray(at,at+length));
    at+=length;
  }
  const session=new S27Live.Session();
  for(const packet of packets)session.feed(packet);
  assert.equal(session.channels.size,17);
  assert.equal(session.channels.get('tsd20').samples.length,1000);
  assert.equal(session.channels.get('tsd20').samples.filter(s=>s.raw===20000).length,2);
  assert.equal(session.utcOffsetUs,Date.UTC(2026,11,25)*1000);
  assert.equal(session.missing,0);
  assert.ok(session.isDemo);
  assert.equal(session.sd,false);
  session.feed(packets[0]);
  session.feed(packets[2]);
  assert.equal(session.missing,1);
  assert.ok(session.latest<50000);
  assert.throws(()=>session.feed(packets[0].subarray(0,12)));
});
test('late join, long recording and sequence wrap keep a bounded history',()=>{
  const session=new S27Live.Session();
  const b=Buffer.alloc(52);
  b.write('S27!');b[5]=1;b[24]=1;b[4]=2;
  for(let sec=0;sec<80;sec++){
    b.writeUInt32LE((sec-5)>>>0,6);b.writeBigUInt64LE(BigInt(sec)*1000000n,12);
    session.feed(b);
  }
  assert.equal(session.channels.get('tsd20').samples.length,31);
  assert.equal(session.missing,0);
  assert.ok(session.sd);
  assert.equal(session.isDemo,false);
});
