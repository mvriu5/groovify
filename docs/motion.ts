export function initMotion() {
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  const groups = [
    ['.preview', 'h2, p, figure'],
    ['.gallery', 'h2, .wrap > p, .albums button, .album-actions'],
    ['.controls', 'h2, .controls-copy p, dl div, .controls-demo'],
    ['.night', '.clockface, h2, p, button, small'],
    ['.steps', 'h2, li'],
    ['.faq', 'h2, details'],
    ['.closing', 'h2, a'],
    ['.dl-setup', 'h2, details']
  ]
  // Stagger only items visible together, so mobile users see each row as it arrives.
  for (const [section, selector] of groups) {
    const observer = new IntersectionObserver(entries => {
      let delay = 0
      for (const entry of entries) {
        if (!entry.isIntersecting) continue
        const el = entry.target
        observer.unobserve(el)
        if (reduced.matches || el.matches(':focus-within')) continue
        // Keep hit targets fixed even when focus finishes a reveal mid-click.
        const interactive = el.matches('a,button,details') || el.querySelector('a,button')
        const animation = el.animate([
          { opacity:0, translate:interactive ? '0 0' : '0 36px', filter:'blur(5px)' },
          { opacity:1, translate:'0 0', filter:'blur(0)' }
        ], { delay, duration:650, easing:'cubic-bezier(.16,1,.3,1)', fill:'backwards' })
        el.addEventListener('focusin', () => animation.finish(), {once:true})
        delay = Math.min(delay + 105, 525)
      }
    }, { rootMargin:'0px 0px -5% 0px' })
    document.querySelector(section)!.querySelectorAll(selector).forEach(el => observer.observe(el))
  }
}

export function initTimer() {
  const clock = document.querySelector<HTMLElement>('.clockface')!
  const options = document.querySelectorAll<HTMLButtonElement>('.durations button')
  options.forEach(button => {
    button.onclick = () => {
      options.forEach(item => item.setAttribute('aria-pressed', String(item === button)))
      const minutes = parseInt(button.textContent)
      clock.querySelector('span')!.textContent = minutes ? minutes + ':00' : '♫'
      clock.querySelector<SVGElement>('.elapsed')!.style.setProperty('--elapsed', (minutes || 60) / 60 * 100 + '%')
    }
  })
}
