import HomePage from './home-page';
import { isPublicPath } from './public/public-page';
import SurveyAnswerPage from './surveys/survey-answer-page';

/** The page for the browser's path: a public token link, else the manager's app. */
export default function Root({ pathname }: { pathname: string }) {
  return isPublicPath(pathname) ? <SurveyAnswerPage /> : <HomePage />;
}
