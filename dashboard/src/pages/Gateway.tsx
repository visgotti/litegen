import { useSearchParams } from 'react-router-dom';
import Tabs from '../components/Tabs';
import ModelsTab from './gateway/ModelsTab';
import OrganizationsTab from './gateway/OrganizationsTab';
import ProvidersTab from './gateway/ProvidersTab';
import RoutesTab from './gateway/RoutesTab';
import SettingsTab from './gateway/SettingsTab';
import '../management.css';

const TABS = [
  { value: 'models', label: 'Models' },
  { value: 'providers', label: 'Providers' },
  { value: 'routes', label: 'Routes' },
  { value: 'organizations', label: 'Organizations' },
  { value: 'settings', label: 'Settings' },
] as const;

/** Gateway admin: runtime models, provider configs, model routes, what each organization may use, and settings. */
export default function Gateway() {
  const [params, setParams] = useSearchParams();
  const tab = TABS.find(t => t.value === params.get('tab'))?.value ?? 'models';
  return (
    <div>
      <h2 className="page-title">Gateway</h2>
      <p className="mg-hint">Change models, provider keys, routing and pricing at runtime. Changes apply to the next request and survive restarts.</p>
      <Tabs label="Gateway settings" testid="gateway-tab" tabs={TABS} value={tab} onChange={t => setParams({ tab: t }, { replace: true })} />
      {tab === 'models' && <ModelsTab />}
      {tab === 'providers' && <ProvidersTab />}
      {tab === 'routes' && <RoutesTab />}
      {tab === 'organizations' && <OrganizationsTab />}
      {tab === 'settings' && <SettingsTab />}
    </div>
  );
}
