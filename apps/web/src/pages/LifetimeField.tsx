import { LIFETIMES, type MachineDays } from '../api';

/** The selector of how long a grant lasts (owner rule of 2026-12-03 21:10: 7, 30, 90 (default), 365 days or never),
 *  on the Add a machine page before the link is issued and in the prove dialog before a renewal. */
export function LifetimeField({ value, onChange, disabled, label = 'The grant lasts' }: { value: MachineDays; onChange: (days: MachineDays) => void; disabled?: boolean; label?: string }) {
  return (
    <label>
      {label}
      <select
        name="days"
        value={value ?? 'never'}
        onChange={(e) => onChange(e.target.value === 'never' ? null : (Number(e.target.value) as MachineDays))}
        disabled={disabled}
      >
        {LIFETIMES.map((option) => (
          <option key={option.label} value={option.value ?? 'never'}>
            {option.label}
          </option>
        ))}
      </select>
    </label>
  );
}
