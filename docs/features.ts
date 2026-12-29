export function initControls() {
  const section = document.querySelector<HTMLElement>('#steuerung')!
  const demo = section.querySelector<HTMLElement>('.controls-demo')!
  const spectrum = demo.querySelector<HTMLElement>('.controls-spectrum')!
  const track = demo.querySelector<HTMLElement>('.controls-track')!
  const volume = demo.querySelector<HTMLElement>('.controls-volume')!
  const play = demo.querySelector<HTMLElement>('[data-key="Space"]')!
  const songs = ['Slow Orbit', 'Nachtfahrt', 'Glass Harbor', 'Kupferdraht']
  let index = 0
  let level = 65
  let paused = false

  if (/Mac|iPhone|iPad/.test(navigator.platform)) {
    section.querySelectorAll('[data-mod]').forEach(label => label.textContent = '⌘')
  }

  for (let n = 0; n < 44; n++) {
    const bar = document.createElement('i')
    bar.style.animationDelay = -Math.random() * 1.24 + 's'
    spectrum.append(bar)
  }

  if ('IntersectionObserver' in window) {
    new IntersectionObserver(([entry]) => {
      spectrum.classList.toggle('offscreen', !entry.isIntersecting)
    }).observe(demo)
  }

  function render() {
    track.textContent = (paused ? 'Ⅱ ' : '▶ ') + songs[index]
    volume.textContent = level + ' %'
    play.setAttribute('aria-label', paused ? 'Abspielen' : 'Pausieren')
    demo.classList.toggle('is-paused', paused)
    spectrum.querySelectorAll("i").forEach((bar, i) => {
      const amplitude = Math.abs(Math.sin(i * .32 + index) * Math.cos(i * .7))
      bar.style.height = 6 + level * (.27 + .67 * amplitude) + '%'
    })
  }

  for (const button of demo.querySelectorAll('button')) {
    let release: number
    button.addEventListener('click', event => {
      // After a pointer click, let Space control playback. Preserve native keyboard activation on buttons.
      if (event.detail) demo.focus({ preventScroll: true })
      switch (button.dataset.key) {
        case 'Space': paused = !paused; break
        case 'ArrowLeft': index = (index + songs.length - 1) % songs.length; break
        case 'ArrowRight': index = (index + 1) % songs.length; break
        case 'ArrowUp': level = Math.min(100, level + 5); break
        case 'ArrowDown': level = Math.max(0, level - 5); break
      }
      button.classList.add('pressed')
      clearTimeout(release)
      release = setTimeout(() => button.classList.remove('pressed'), 160)
      render()
    })
  }

  demo.tabIndex = 0
  demo.addEventListener('keydown', event => {
    if (event.altKey || event.shiftKey) return
    const space = event.code === 'Space' && event.target === demo
    const arrow = event.code.startsWith('Arrow') && (event.ctrlKey || event.metaKey)
    if (!space && !arrow) return
    event.preventDefault()
    if (!space || !event.repeat) demo.querySelector<HTMLElement>('[data-key="' + event.code + '"]')!.click()
  })
  render()
}
