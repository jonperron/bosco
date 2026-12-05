import HomePage from './home-page';
import PublicPage, { isPublicPath } from './public/public-page';

/** The page for the browser's path: a public token link, else the manager's app. */
export default function Root({ pathname }: { pathname: string }) {
  return isPublicPath(pathname) ? <PublicPage /> : <HomePage />;
}
