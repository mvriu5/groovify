// Each bar has a bass note and a four-note voicing (MIDI pitches).
// The eight melody steps index that voicing, with null for rests.
export const groove = (() => {
  const songs = [
    { // Slow Orbit
      bpm: 74, wave: 'sine' as const,
      bars: [[38, 53, 57, 60, 64], [34, 53, 57, 60, 62], [41, 52, 57, 60, 65], [36, 52, 55, 60, 62]],
      melody: [3, null, null, 2, 1, null, 4, null],
    },
    { // Glass Harbor
      bpm: 92, wave: 'sine' as const,
      bars: [[43, 54, 57, 59, 62], [40, 55, 59, 62, 66], [36, 55, 59, 62, 64], [38, 54, 57, 62, 64]],
      melody: [null, 1, 3, 4, null, 2, null, 3],
    },
    { // Velvet Static
      bpm: 83, wave: 'triangle' as const,
      bars: [[33, 52, 55, 59, 60], [40, 50, 55, 59, 62], [41, 52, 55, 57, 60], [38, 53, 57, 60, 64]],
      melody: [4, null, 3, null, null, 1, 2, 1],
    },
  ]
  let finish: (() => void) | null

  function stop() {
    finish?.()
    finish = null
  }

  function play(index: number) {
    stop()
    const { bpm, wave, bars, melody } = songs[index]
    const ctx = new AudioContext()
    ctx.resume()
    const step = 30 / bpm
    const master = ctx.createGain()
    master.gain.value = .58
    master.connect(ctx.destination)
    const echo = ctx.createDelay()
    echo.delayTime.value = step * 1.5
    const feedback = ctx.createGain()
    feedback.gain.value = .28
    echo.connect(feedback)
    feedback.connect(echo)
    feedback.connect(master)

    function note(time: number, pitch: number, volume: number, duration: number, type: OscillatorType = 'sine', attack = .015) {
      const osc = ctx.createOscillator()
      const env = ctx.createGain()
      osc.type = type
      osc.frequency.value = 440 * 2 ** ((pitch - 69) / 12)
      env.gain.setValueAtTime(0, time)
      env.gain.linearRampToValueAtTime(volume, time + attack)
      env.gain.exponentialRampToValueAtTime(.0001, time + duration)
      osc.connect(env)
      env.connect(master)
      if (pitch >= 60) env.connect(echo)
      osc.start(time)
      osc.stop(time + duration)
    }

    let next = ctx.currentTime + .025
    let count = 0
    function schedule() {
      const now = ctx.currentTime
      if (next < now) next = now + .025
      while (next < now + .18) {
        const bar = bars[Math.floor(count / 8) % bars.length]
        const i = count % 8
        const time = next + (i % 2) * step * .075
        if (!i) {
          bar.slice(1).forEach((pitch, n) => note(time + n * .023, pitch, .093, step * 11, 'sine', .18))
        }
        if (i === 0 || i === 5) {
          note(time, bar[0], .24, step * 4)
          note(time, 33, .18, .24, 'sine', .004)
        }
        const tone = melody[i]
        if (tone !== null) note(time, bar[tone] + 12, .077, step * 4, wave)
        next += step
        count++
      }
    }
    schedule()
    const timer = setInterval(schedule, 75)
    finish = () => {
      clearInterval(timer)
      master.gain.setTargetAtTime(0, ctx.currentTime, .012)
      setTimeout(() => ctx.close(), 100)
    }
  }
  return { play, stop }
})()
