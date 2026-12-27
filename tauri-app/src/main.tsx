import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './index.css';
import { i18nReady } from './i18n';
import { startEditorSync } from './services/editorSync';

function renderApp() {
  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

void Promise.allSettled([i18nReady, startEditorSync()]).then(renderApp);
