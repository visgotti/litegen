import { availablePresets, PRESETS, type ScopePreset } from '../pages/key-scopes';

interface Props {
  /** The selected preset; `custom` when the scopes were typed. */
  preset: ScopePreset;
  canGrantAdmin: boolean;
  /** Called with the chosen preset and, for a named preset, its scopes. */
  onPick: (preset: ScopePreset, scopes: string | null) => void;
  testId: string;
}

/** LiteLLM-style key types as radio buttons above a key's scopes field. */
export default function ScopePresetPicker({ preset, canGrantAdmin, onPick, testId }: Props) {
  const options = availablePresets(canGrantAdmin);
  const hint = preset === 'custom' ? 'Type the scopes: generate, read and/or admin.' : PRESETS[preset].description;
  return (
    <div>
      <div role="radiogroup" aria-label="Key access" className="row-actions" data-testid={testId}>
        {options.map(p => (
          <label key={p} className="toggle-row">
            <input
              type="radio"
              name={testId}
              value={p}
              data-testid={`${testId}-${p}`}
              checked={preset === p}
              onChange={() => onPick(p, p === 'custom' ? null : PRESETS[p].scopes)}
            />
            {p === 'custom' ? 'Custom' : PRESETS[p].label}
          </label>
        ))}
      </div>
      <div className="mg-muted mg-small">{hint}</div>
    </div>
  );
}
