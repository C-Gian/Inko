import { mount } from 'svelte'
import '@fontsource-variable/bricolage-grotesque/opsz.css'
import './tokens.css'
import App from './App.svelte'
import { start } from './lib/store.svelte'

start().then(() => mount(App, { target: document.getElementById('app')! }))
