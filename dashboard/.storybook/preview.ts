import type { Preview } from '@storybook/react-vite';
// The app's one stylesheet (App.tsx imports it): without it every story renders unstyled.
import '../src/App.css';

const preview: Preview = {
  parameters: {
    layout: 'padded',
    backgrounds: {
      // The dashboard renders on this ground throughout (Generations.tsx,
      // the inspector's dark background), so stories must too or every
      // component reads wrong. `light` is for checking the viewer's contrast.
      options: {
        dashboard: { name: 'Dashboard', value: '#0d1117' },
        light: { name: 'Light', value: '#ffffff' },
      },
    },
  },
  initialGlobals: {
    backgrounds: { value: 'dashboard' },
  },
};

export default preview;
