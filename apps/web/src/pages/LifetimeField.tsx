import { LIFETIMES, type MachineDays } from '../api';
import { useT, type MessageKey, type Translate } from '../i18n';

/** The selector of how long a grant lasts (owner rule of 2026-12-03 21:10: 7, 30, 90 (default), 365 days or never),
 *  on the Add a machine page before the link is issued and in the prove dialog before a renewal. */

/** The label of each choice of LIFETIMES (src/api), by the value its option carries (`never` for null). */
const LABELS: Record<string, MessageKey> = { '7': 'add.lifetime_7', '30': 'add.lifetime_30', '90': 'add.lifetime_90', '365': 'add.lifetime_365', never: 'add.lifetime_never' };

/** How long a grant lasts, in the words a sentence uses ("90 days", "never"); 90 days for a value that is no choice. */
export function lifetimeLabel(days: MachineDays, t: Translate): string {
  return days === null ? t('add.lifetime_never_inline') : t(LABELS[String(days)] ?? 'add.lifetime_90');
}

export function LifetimeField({ value, onChange, disabled, label }: { value: MachineDays; onChange: (days: MachineDays) => void; disabled?: boolean; label?: string }) {
  const t = useT();
  return (
    <label>
      {label ?? t('add.lifetime_label')}
      <select
        name="days"
        value={value ?? 'never'}
        onChange={(e) => onChange(e.target.value === 'never' ? null : (Number(e.target.value) as MachineDays))}
        disabled={disabled}
      >
        {LIFETIMES.map((days) => (
          <option key={days ?? 'never'} value={days ?? 'never'}>
            {t(LABELS[days ?? 'never'])}
          </option>
        ))}
      </select>
    </label>
  );
}
