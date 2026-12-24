import { mount } from 'svelte'
import '@fontsource-variable/bricolage-grotesque/opsz.css'
import './tokens.css'
import App from './App.svelte'
import { bridge } from './lib/api'
import { start, store } from './lib/store.svelte'

start().then(() => mount(App, { target: document.getElementById('app')! }))
// Per le prove in un browser: permette di osservare lo stato.
if (bridge) Object.assign(window, { inko: store })
