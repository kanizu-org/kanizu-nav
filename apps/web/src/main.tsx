import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import './styles/app.css';

// Font faces with long unicode-range lists, kept out of the stylesheet that the first paint waits for.
void import('./styles/fonts-kanji.css');
void import('./styles/fonts-ext.css');

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
