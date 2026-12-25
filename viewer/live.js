// Live history is bounded even when a tab is hidden. Preserve all received samples
// for the visible interval, including error and out-of-range records.
(() => {
  'use strict';
  class Session {
    constructor() {
      this.channels = new Map();
      this.lastSeq = null;
      this.first = Infinity;
      this.latest = 0;
      this.trimAt = 0;
      this.missing = 0;
      this.utcOffsetUs = null;
      this.clockWarning = false;
    }

    feed(bytes) {
      const batch = SensorLog.packet(bytes);
      const seq = new DataView(bytes.buffer, bytes.byteOffset).getUint32(6,true);
      if (this.lastSeq !== null) {
        const delta = (seq-this.lastSeq)>>>0;
        if (delta>0x7fffffff || !delta || batch.isDemo!==this.isDemo)
          Object.assign(this,new Session());
        else this.missing += delta-1;
      }
      this.lastSeq = seq;
      this.isDemo = batch.isDemo;
      this.sd = !!(bytes[4]&2);
      for (const s of batch.sync) {
        if(s.utcUs===null) continue;
        const offset=s.utcUs-s.us;
        if(this.utcOffsetUs===null) this.utcOffsetUs=offset;
        if(Math.abs(this.utcOffsetUs-offset)>1000) this.clockWarning=true;
      }
      for (const c of batch.channels) {
        const saved = this.channels.get(c.id);
        if(saved){
          const a=saved.samples, unsorted=a.length && a[a.length-1].us>c.samples[0].us;
          a.push(...c.samples);
          if(unsorted)a.sort((x,y)=>x.us-y.us);
        } else this.channels.set(c.id,c);
        this.first=Math.min(this.first,c.samples[0].us);
        this.latest=Math.max(this.latest,c.samples[c.samples.length-1].us);
      }
      if(this.latest>=this.trimAt){
        this.trimAt=this.latest+250000;
        const cutoff=this.latest-30000000;
        for(const c of this.channels.values()){
          let n=0;
          while(n<c.samples.length && c.samples[n].us<cutoff)n++;
          if(n)c.samples.splice(0,n);
        }
      }
    }
  }
  globalThis.S27Live={Session};
})();
