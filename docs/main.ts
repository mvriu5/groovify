import './site.css'
import './features.css'
import './explore.css'
import './download.css'
import { header, landing, downloads, footer } from './views'
import { initPlayer } from './player'
import { initControls } from './features'
import { initMotion, initTimer } from './motion'

document.querySelector('#app')!.innerHTML = header + landing + downloads + footer
const stopPlayer = initPlayer()
initControls()
initTimer()
initMotion()

const copy = document.querySelector<HTMLButtonElement>('.dl-uri button')!
const uri = document.querySelector<HTMLElement>('.dl-uri code')!
let reset: number
copy.hidden = false
copy.onclick = async () => {
  try {
    await navigator.clipboard.writeText(uri.textContent)
    copy.textContent = 'Kopiert ✓'
  } catch {
    window.getSelection()?.selectAllChildren(uri)
    copy.textContent = 'Bitte manuell kopieren'
  }
  clearTimeout(reset)
  reset = window.setTimeout(() => { copy.textContent = 'Kopieren' }, 2500)
}

type View = 'home' | 'download'
type Page = { view: View; y?: number; section?: string }
const home = document.getElementById('home')!
const download = document.getElementById('download')!
const title = document.title
let active: View = 'home'
history.scrollRestoration = 'manual'

function show(page: Page) {
  const changed = page.view !== active
  active = page.view
  if (active === 'download') stopPlayer()
  home.hidden = active !== 'home'
  download.hidden = active !== 'download'
  document.title = active === 'home' ? title : 'Groovify für macOS und Windows herunterladen'
  const section = page.section && document.getElementById(page.section)
  const target = section || (home.hidden ? download : home)
  target.tabIndex = -1
  target.focus({preventScroll:true})
  const top = page.y ?? (section ? section.getBoundingClientRect().top + scrollY : 0)
  scrollTo({top, behavior: changed || page.y !== undefined ? 'instant' : 'auto'})
}

const initial: Page = history.state?.view === 'download' ? history.state : { view:'home' }
history.replaceState(initial, '', './')
if (initial.view !== active) show(initial)
window.addEventListener('popstate', event => show(event.state ?? {view:'home'}))
document.querySelectorAll<HTMLAnchorElement>('a[data-view]').forEach(link => {
  link.onclick = event => {
    event.preventDefault()
    const page: Page = {
      view: link.dataset.view === 'download' ? 'download' : 'home',
      section: link.dataset.section
    }
    if (page.view !== active) {
      history.replaceState({view:active, y:scrollY}, '')
      history.pushState(page, '')
    }
    show(page)
  }
})
