import { groove } from './sound'
import { covers } from './views'

const tracks = [
  ['Slow Orbit', 'Mira Fane', '#ff501c'],
  ['Glass Harbor', 'Orin & Vale', '#305aff'],
  ['Velvet Static', 'Noor Hale', '#9abd24']
]

export function initPlayer() {
  const deck = document.querySelector<HTMLElement>('.deck')!
  const [previous, listen, next] = deck.querySelectorAll('button')
  const sleeve = deck.querySelector<HTMLElement>('.sleeve')!
  const image = sleeve.querySelector('img')!
  const caption = deck.querySelector('.transport > span')!
  const gallery = document.querySelector<HTMLElement>('.gallery')!
  const albums = gallery.querySelectorAll<HTMLButtonElement>('.albums button')
  const sample = gallery.querySelector<HTMLButtonElement>('#sample')!
  const dialog = gallery.querySelector('dialog')!
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  let current = 0

  for (let i = 0; i < 29; i++) {
    const bar = document.createElement('i')
    bar.style.height = (6 + 30 * Math.abs(Math.sin(i * 1.8) * Math.sin(i * .32))) + 'px'
    bar.style.animationDelay = -i * .17 + 's'
    deck.querySelector('.wave')!.append(bar)
  }

  function play(playing: boolean) {
    deck.classList.toggle('playing', playing)
    if (playing) groove.play(current)
    else groove.stop()
    sample.textContent = playing ? '■ Stoppen' : '▶ Hörprobe'
    listen.setAttribute('aria-label', playing ? 'Hörprobe stoppen' : 'Hörprobe abspielen')
    listen.querySelector('path')!.setAttribute('d', playing ? 'M5 4h14v16H5z' : 'M6 3v18l15-9z')
  }

  function select(index: number) {
    current = (index + tracks.length) % tracks.length
    const [title, artist, accent] = tracks[current]
    deck.style.setProperty('--accent', accent)
    gallery.style.setProperty('--tone', accent)
    albums.forEach((item, i) => item.setAttribute('aria-pressed', String(current === i)))
    image.src = covers[current]
    image.dataset.index = String(current)
    sleeve.querySelector('span')!.textContent = title
    sleeve.querySelector('small')!.textContent = artist.toUpperCase()
    sleeve.querySelector('b')!.textContent = 'GRV — 00' + (current + 1)
    caption.firstChild!.textContent = title + ' '
    caption.lastChild!.textContent = '· ' + artist
    if (deck.classList.contains('playing')) groove.play(current)
    if (!reduced.matches) {
      sleeve.animate([{ transform:'translateX(-6%) rotate(-5deg)', opacity:.4 }, { transform:'none', opacity:1 }], 400)
      deck.querySelector('.disc')!.animate([{ translate:'-30%' }, { translate:'0%' }], 550)
    }
  }

  image.dataset.index = '0'
  previous.onclick = () => select(current - 1)
  next.onclick = () => select(current + 1)
  sample.onclick = listen.onclick = () => play(!deck.classList.contains('playing'))
  albums.forEach((item, index) => item.onclick = () => select(index))
  gallery.querySelector<HTMLButtonElement>('.enlarge')!.onclick = () => {
    dialog.querySelector('img')!.src = covers[current]
    dialog.querySelector('strong')!.textContent = tracks[current].slice(0, 2).join(' · ')
    dialog.showModal()
  }
  window.addEventListener('pagehide', () => play(false))
  return () => { dialog.close(); play(false) }
}
