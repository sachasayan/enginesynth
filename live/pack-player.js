// Copy this standalone ES module into the game. Only decoded recordings run in a race.
export async function loadEnginePack(context, manifestURL, destination = context.destination) {
  const url = new URL(manifestURL, document.baseURI);
  const read = async path => {
    const response = await fetch(new URL(path, url));
    if (!response.ok) throw Error('Cannot load engine audio: ' + path);
    return response;
  };
  const pack = await (await read(url)).json();
  if (pack.format !== 'enginesynth-1') throw Error('Unsupported engine bank');
  const loops = Object.values(pack.loops).flat();
  await Promise.all([...loops, ...Object.values(pack.events)].map(async item => {
    item.buffer = await context.decodeAudioData(await (await read(item.file)).arrayBuffer());
  }));
  const bus = context.createGain();
  bus.connect(destination);
  const playing = new Set();
  const active = new Map();
  let last = null, boost = 0, lastLift = -1, lastTip = -1, disposed = false;
  let tipArmed = false, liftArmed = false;

  function start(item, loop, time, gain, speed) {
    const source = context.createBufferSource(), level = context.createGain();
    source.buffer = item.buffer; source.loop = loop;
    source.playbackRate.value = speed;
    level.gain.value = gain;
    source.connect(level); level.connect(bus);
    playing.add(source);
    source.onended = () => { source.disconnect(); level.disconnect(); playing.delete(source); };
    source.start(time);
    return {source, level};
  }

  function shot(key, strength, time = context.currentTime) {
    const item = pack.events[key];
    if (item && !disposed && strength > 0) start(item, false, time, strength, 1);
  }

  // Schedule at most two adjacent points per load bank, plus idle and brief fade tails.
  function update(rpm, throttle, time = context.currentTime) {
    if (disposed || !Number.isFinite(rpm) || !Number.isFinite(throttle)) return;
    const dt = last == null ? 0 : Math.max(0, time - last);
    const load = Math.max(0, Math.min(1, throttle));
    rpm = Math.max(pack.idle, Math.min(rpm, pack.redline));
    // An analog pedal can take many updates to cross the dead band.
    if (load < .15) tipArmed = true;
    if (load > .3) {
      if (tipArmed && time - lastTip > .3) {
        shot('tip', load * .55, time); lastTip = time;
      }
      tipArmed = false;
      liftArmed = true;
    }
    if (load < .28 && liftArmed && time - lastLift > .5) {
      if (boost > .3) {
        shot(pack.valve === 'vent' ? 'bov' : 'recirc', boost * .48, time);
        boost *= .25;
      }
      const amount = Math.min(1, rpm / (pack.redline * .7));
      shot('lift', amount * .65, time); shot('overrun', amount, time);
      lastLift = time;
    }
    if (load < .28) liftArmed = false;
    // Estimate charge separately from the instantaneous pedal position.
    const target = load * Math.max(0, Math.min(1, (rpm / pack.redline - .2) / .47));
    boost += (target - boost) * (1 - Math.exp(-dt * (target > boost ? 2.8 : 5)));
    last = time;
    for (const v of active.values()) v.weight = 0;
    const set = (item, weight) => {
      if (weight < .0001) return;
      if (!active.has(item)) active.set(item, start(item, true, time, 0, rpm / item.rpm));
      active.get(item).weight = weight;
    };
    function blend(bank, gain) {
      let i = 0;
      while (i + 1 < bank.length && bank[i+1].rpm < rpm) i++;
      const a = bank[i], b = bank[i+1];
      if (!b || rpm <= a.rpm) return set(a, gain);
      const angle = Math.PI / 2 * (rpm - a.rpm) / (b.rpm - a.rpm);
      set(a, gain * Math.cos(angle)); set(b, gain * Math.sin(angle));
    }
    const idle = Math.max(0, 1 - (rpm - pack.idle) / (.65 * pack.idle)) * (1 - load);
    const bed = Math.sqrt(1 - idle * idle);
    set(pack.loops.idle[0], idle);
    const on = bed * Math.sin(load * Math.PI / 2);
    if (pack.loops.building) {
      const angle = Math.PI / 2 * Math.min(1, boost * 1.2) ** 2;
      blend(pack.loops.building, on * Math.cos(angle));
      blend(pack.loops.on, on * Math.sin(angle));
    } else blend(pack.loops.on, on);
    // A warmed, isolated coast loop has more automatic gain than a live
    // closed throttle immediately following hard acceleration.
    blend(pack.loops.off, .64 * bed * Math.cos(load * Math.PI / 2));
    for (const [item, v] of active) {
      v.level.gain.setTargetAtTime(v.weight, time, .012);
      v.source.playbackRate.setTargetAtTime(rpm / item.rpm, time, .009);
      if (!v.weight) { v.source.stop(time + .09); active.delete(item); }
    }
  }
  function dispose() {
    if (disposed) return;
    disposed = true;
    bus.disconnect();
    for (const source of playing) source.stop();
    active.clear(); playing.clear();
  }
  return {update, dispose, output: bus, idle: pack.idle, redline: pack.redline};
}
