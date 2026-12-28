import { createContext, useContext } from 'react';

/** What the page is called that is drawn inside: what its entry in the menu is (`PAGES`, App.tsx). */
export const PageName = createContext('');

export const usePageName = () => useContext(PageName);
