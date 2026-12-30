import mark from './images/mark.svg'
import screenshot from './images/app.png'
import orbit from './images/cover-0.jpg'
import harbor from './images/cover-1.jpg'
import velvet from './images/cover-2.jpg'

export const covers = [orbit, harbor, velvet]
export const header = `
<header class="mast wrap">
    <a class="brand" href="./" data-view="home"><img src="${mark}" width="43" height="40" alt="">Groovify</a>
    <nav aria-label="Main navigation">
      <a href="./" data-view="home" data-section="features">Features</a>
      <a href="./" data-view="home" data-section="faq">FAQ</a>
      <a href="https://github.com/mvriu5/groovify">GitHub ↗</a>
    </nav>
    <a class="btn" href="./" data-view="download">Download <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 2v14m-6-6 6 6 6-6M3 16v5h18v-5"/></svg></a>
  </header>
`
export const landing = `
<main id="home">
    <section class="hero wrap">
      <div class="intro">
        <h1>Just you.<br>And <em>music.</em></h1>
        <p>Groovify is a lightweight Spotify player for macOS and Windows. No podcasts, no distractions.</p>
        <div class="actions">
          <a class="btn orange" href="./" data-view="download"><svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 2v14m-6-6 6 6 6-6M3 16v5h18v-5"/></svg>Get Groovify</a>
          <a href="./" data-view="home" data-section="features">Learn more <span>↓</span></a>
        </div>
      </div>
      <div class="deck" role="group" aria-label="Audio samples">
        <div class="art" aria-hidden="true">
          <div class="disc"><div class="label">Groovify<br><i>33 ⅓</i></div></div>
          <div class="sleeve">
            <img src="${covers[0]}" alt="" fetchpriority="high">
            <span>Slow Orbit</span><small>MIRA FANE</small>
            <b>GRV — 001</b>
          </div>
        </div>
        <div class="transport">
          <button aria-label="Previous sample"><svg viewBox="0 0 24 24"><path d="M4 4h3v16H4zm16 0L8 12l12 8z"/></svg></button>
          <button aria-label="Play sample" class="listen"><svg viewBox="0 0 24 24"><path d="M6 3v18l15-9z"/></svg></button>
          <button aria-label="Next sample"><svg viewBox="0 0 24 24"><path d="M17 4h3v16h-3zM4 4v16l12-8z"/></svg></button>
          <div class="wave" aria-hidden="true"></div>
          <span aria-live="polite">Slow Orbit <span>· Mira Fane</span></span>
        </div>
      </div>
    </section>
    <div class="strip" aria-hidden="true"><div><span>Native App</span><span>Spotify Connect</span><span>No Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span><span>Native App</span><span>Spotify Connect</span><span>No Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span><span>Native App</span><span>Spotify Connect</span><span>No Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span></div></div>
    <section class="preview wrap" id="features">
      <div>
        <h2>Your music.<br>At a glance.</h2>
        <p>Press Ctrl + K (⌘ + K on Mac) to search, or browse your playlists. Three animated bars mark the track that’s playing. Hover over the timeline to see the exact time before you jump.</p>
      </div>
      <figure><img src="${screenshot}" width="1120" height="760" loading="lazy" alt="Groovify showing Liked Songs and the playback controls"><figcaption>Groovify saves lists locally so they open faster next time.</figcaption></figure>
    </section>
    <section class="gallery" aria-labelledby="gallery-title">
      <div class="wrap">
        <h2 id="gallery-title">What does color sound like?</h2>
        <p>As each track starts, its cover fades in and the player picks up its colors. Choose a record to see it in action.</p>
        <div class="albums">
          <button aria-pressed="true"><img src="${covers[0]}" alt="" loading="lazy">Slow Orbit</button>
          <button aria-pressed="false"><img src="${covers[1]}" alt="" loading="lazy">Glass Harbor</button>
          <button aria-pressed="false"><img src="${covers[2]}" alt="" loading="lazy">Velvet Static</button>
        </div>
        <div class="album-actions">
          <button class="btn" id="sample">▶ Preview</button>
          <button class="enlarge">Full screen ↗</button>
        </div>
        <p class="album-tip">Press F in Groovify to see the cover in full screen.</p>
      </div>
      <dialog aria-label="Cover art">
        <form method="dialog"><button aria-label="Exit full screen">×</button></form>
        <img alt="" src="${covers[0]}">
        <strong>Slow Orbit</strong>
      </dialog>
    </section>
    <section class="controls" id="controls" aria-labelledby="controls-title">
  <div class="wrap controls-layout">
    <div class="controls-copy">
      <h2 id="controls-title">Take control.</h2>
      <p>Control playback on your phone, computer or speaker. The floating mini player keeps the cover, track title and controls within reach while you work.</p>
      <dl>
        <div><dt>Play / Pause</dt><dd>Space</dd></div>
        <div><dt>Change track</dt><dd><span data-mod>Ctrl</span> + ← / →</dd></div>
        <div><dt>Volume</dt><dd><span data-mod>Ctrl</span> + ↓ / ↑</dd></div>
      </dl>
    </div>
    <div class="controls-demo" role="group" aria-label="Try the keyboard shortcuts" aria-describedby="controls-hint">
      <div class="controls-deck">
        <div class="controls-display">
          <div class="controls-info" role="status" aria-atomic="true">
            <span class="controls-track">Slow Orbit</span>
            <span class="controls-volume">65%</span>
          </div>
          <div class="controls-spectrum" aria-hidden="true"></div>
        </div>
        <div class="controls-keys">
          <button type="button" data-key="Space" aria-label="Pause">
            <svg viewBox="0 0 32 20" fill="currentColor" aria-hidden="true"><path d="M2 2v16l13-8zM19 2h4v16h-4zM26 2h4v16h-4z"/></svg>
          </button>
          <button type="button" data-key="ArrowLeft" aria-label="Previous track">←</button>
          <button type="button" data-key="ArrowUp" aria-label="Volume up">↑</button>
          <button type="button" data-key="ArrowDown" aria-label="Volume down">↓</button>
          <button type="button" data-key="ArrowRight" aria-label="Next track">→</button>
        </div>
      </div>
      <p id="controls-hint">Silent demo · Click a key, then try the shortcuts.</p>
    </div>
  </div>
</section>

    <section class="night" aria-labelledby="night-title">
      <div class="wrap">
        <div class="clockface" aria-hidden="true">
          <svg viewBox="0 0 200 200">
            <circle cx="100" cy="100" r="95" pathLength="120"/>
          </svg>
          <svg class="elapsed" viewBox="0 0 200 200">
            <circle cx="100" cy="100" r="95" pathLength="120"/>
          </svg>
          <span>30:00</span>
        </div>
        <div class="night-copy">
          <h2 id="night-title">One more song.<br><em>Then sleep.</em></h2>
          <p>Set the sleep timer to pause your music after a few minutes or at the end of the current track.</p>
          <div class="durations" role="group" aria-label="Sleep timer preview">
            <button aria-pressed="false">15 min</button>
            <button aria-pressed="true">30 min</button>
            <button aria-pressed="false">45 min</button>
            <button aria-pressed="false">60 min</button>
            <button aria-pressed="false">End of track</button>
          </div>
          <small>Preview only · The timer won’t stop the audio sample.</small>
        </div>
      </div>
    </section>
    <section class="steps wrap" aria-labelledby="steps-title">
      <h2 id="steps-title">Play your first song.</h2>
      <ol>
        <li><h3>Get the app</h3><p>Download the installer or ZIP for Windows or macOS.</p><a href="./" data-view="download">Download ↗</a></li>
        <li><h3>Connect to Spotify</h3><p>Enter your Client ID and sign in with Spotify Premium.</p><a href="./" data-view="download" data-section="setup">Setup guide ↗</a></li>
        <li><h3>Pick a device</h3><p>Control Spotify on your phone or play music directly in Groovify with Soloist.</p><a href="https://github.com/mvriu5/groovify#play-music">Set up Soloist ↗</a></li>
      </ol>
    </section>
    <section class="faq wrap" id="faq">
      <h2>Questions?</h2>
      <div>
        <details><summary>What do I need to use Groovify?</summary><p>You’ll need Spotify Premium and the Client ID of your own Spotify app. The <a href="./" data-view="download" data-section="setup">setup guide</a> walks you through signing in.</p></details>
        <details><summary>Can I listen on my computer?</summary><p>Yes. Set up <a href="https://github.com/mvriu5/groovify#play-music">Spotify Soloist</a> in Groovify once. You can also control Spotify on your computer, phone or speaker.</p></details>
        <details><summary>What makes Groovify lightweight?</summary><p>Groovify’s interface runs natively using Rust and GPUI, without an embedded browser. It focuses on songs, albums and playlists.</p></details>
        <details><summary>Can I see the last song I played on my phone?</summary><p>Yes, if Spotify reports it as the current track or includes it in your listening history. When nothing is playing, Groovify shows the last known track and its cover. Press Play to start it from the beginning.</p></details>
        <details><summary>Where does Groovify store my data?</summary><p>Your sign-in details stay in the macOS Keychain or Windows Credential Manager. Groovify saves your settings, lists, covers and last track in your home folder under <code>.groovify</code>.</p></details>
      </div>
    </section>
    <div class="closing"><h2>Get started.</h2><a class="btn" href="./" data-view="download">Download Groovify ↓</a></div>
  </main>
`
export const downloads = `
<main id="download" hidden class="downloads wrap">
    <h1>Get Groovify<span>.</span></h1>
    <p class="dl-lead">You’ll need Spotify Premium and your own Client ID. <a href="./" data-view="download" data-section="setup">See how</a></p>

    <div class="dl-options">
      <article class="dl-sleeve">
        <div class="dl-record" aria-hidden="true"></div>
        <svg width="40" height="40" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M17.3.6a5.6 5.6 0 0 1-4.9 5.8A5.5 5.5 0 0 1 17.3.6ZM21.4 17.3c-.9 2.4-2.8 6.1-5 6.1-1.6 0-2.2-1-4.1-1-1.8 0-2.7 1-4.1 1-2.3 0-5.8-5.2-5.8-10.2 0-4.1 2.5-6.6 5.6-6.6 1.7 0 3.2 1.1 4.2 1.1 1.1 0 2.8-1.3 4.7-1.2 1.7.1 3.4.8 4.5 2.4-3.8 2.3-3.6 6.9 0 8.4Z"/>
        </svg>
        <h2>macOS</h2>
        <p>Apple Silicon · ARM64</p>
        <a class="btn" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-macOS-ARM64.pkg" aria-label="Download the macOS installer (.pkg)">
          <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>
          Download .pkg
        </a>
        <a class="dl-zip" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-macOS-ARM64.zip" aria-label="Download the macOS ZIP file">Without installer (.zip)</a>
      </article>
      <article class="dl-sleeve dl-windows">
        <div class="dl-record" aria-hidden="true"></div>
        <svg width="40" height="40" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M1 1h10.35v10.35H1zm11.65 0H23v10.35H12.65zM1 12.65h10.35V23H1zm11.65 0H23V23H12.65z"/>
        </svg>
        <h2>Windows</h2>
        <p>Intel or AMD · x64</p>
        <a class="btn" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-Windows-X64-Setup.exe" aria-label="Download the Windows installer (.exe)">
          <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>
          Download .exe
        </a>
        <a class="dl-zip" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-Windows-X64.zip" aria-label="Download the Windows ZIP file">Without installer (.zip)</a>
      </article>
    </div>
    <div class="dl-meta">
      <span>These files don’t have a verified publisher signature. Your system may show a warning the first time you open them.</span>
      <a href="https://github.com/mvriu5/groovify/releases/latest/download/SHA256SUMS.txt">SHA-256 checksums</a>
      <a href="https://github.com/mvriu5/groovify/releases">All releases ↗</a>
    </div>

    <section class="dl-setup" id="setup">
      <h2>Getting started<span>.</span></h2>
      <div>
        <details open>
          <summary>Get your Client ID</summary>
          <p>Open the <a href="https://developer.spotify.com/dashboard" target="_blank" rel="noopener">Spotify Dashboard ↗</a> and create an app with <strong>Web API</strong> enabled. Add this address as a <strong>Redirect URI</strong> and save your app.</p>
          <div class="dl-uri">
            <code>http://127.0.0.1:8989/login</code>
            <button type="button" aria-live="polite" hidden>Copy</button>
          </div>
          <p>You’ll find the Client ID in your new app’s settings.</p>
        </details>
        <details>
          <summary>Connect to Spotify</summary>
          <p>Open Groovify and paste your Client ID. Select <strong>Connect</strong> and approve access in your browser using your Spotify Premium account.</p>
        </details>
        <details>
          <summary>Choose a playback device</summary>
          <p>Open Spotify on your phone or computer. Click the devices icon in the bottom right corner of Groovify, choose your device and play a song.</p>
          <p>Want to listen directly in Groovify? Follow the <a href="https://github.com/mvriu5/groovify#play-music">Spotify Soloist setup guide ↗</a>.</p>
        </details>
      </div>
    </section>
  </main>
`
export const footer = `
<footer class="wrap end">
    <a class="brand" href="./" data-view="home"><img src="${mark}" width="38" height="36" alt="">Groovify</a>
    <small>Groovify is an independent project with no affiliation with Spotify.</small>
    <a href="./" data-view="download">Download</a>
    <a href="https://github.com/mvriu5/groovify">GitHub ↗</a>
  </footer>
`
