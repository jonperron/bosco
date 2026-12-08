import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

// Self-hosted fonts: bundled with the app, never fetched from a third-party CDN.
import '@fontsource-variable/inter';
import '@fontsource-variable/space-grotesk';
import './app.css';
import './rows.css';
import './teams/teams.css';
import './career/budget.css';
import './tasks/tasks.css';
import './surveys/surveys.css';
import './budget/budget.css';
import './dora/dora.css';
import './feeds/feeds.css';
import Root from './root';
import './i18n';

const container = document.getElementById('root');
if (container === null) {
  throw new Error('#root element missing from index.html');
}

const root = createRoot(container);
root.render(
  <StrictMode>
    <Root pathname={window.location.pathname} />
  </StrictMode>,
);
