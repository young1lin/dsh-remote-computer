// The live traffic ECG (design docs/designs/hub-event-bus-2026-12-07.md section 7, T9): a canvas
// with two left-scrolling traces - browser WIRE in (green) and out (amber) - fed by the bus's
// binary traffic samples. The tunnel rates always ride in the frame, so the overlay toggle is
// client-side; the machine selector picks the aggregate (slot 0) or one machine's slot, also
// client-side (one 'all' subscription). The Y axis auto-scales (B/s to MB/s), the current values
// are DRAWN ON THE CANVAS, and every colour comes from the CSS tokens through getComputedStyle,
// re-read on a theme change. No inline style: the canvas width/height are drawing attributes.
import { useCallback, useEffect, useRef, useState } from 'react';
import { getBus, type BusDelivery, type BusState } from '../bus';
import { appendPoint, formatRate, niceMax, seriesMax, traceXY, type EcgPoint } from '../ecg';
import { useT } from '../i18n';
import { useTheme } from '../theme';

export interface EcgMachine {
  id: string;
  name: string;
}

/** The token of each trace and line (dsh-tokens.css, light and dark sets on body). */
const TOKEN = {
  wireIn: '--dsw-alias-state-success-primary',
  wireOut: '--dsw-alias-state-warn-primary',
  tunnelIn: '--dsw-alias-chart-messages',
  tunnelOut: '--dsw-alias-chart-tools',
  grid: '--dsw-alias-border-l3',
  faint: '--dsw-alias-label-tertiary',
} as const;

function tokenColor(name: string, fallback: string): string {
  const value = getComputedStyle(document.body).getPropertyValue(name).trim();
  return value === '' ? fallback : value;
}

export function TrafficEcg({ machines }: { machines: EcgMachine[] }) {
  const t = useT();
  const theme = useTheme();
  const [machine, setMachine] = useState<string>('all');
  const [overlay, setOverlay] = useState(false);
  const [busState, setBusState] = useState<BusState>(() => getBus().getState());
  const [refusal, setRefusal] = useState<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  /** One ring per series: '0:0' the account aggregate, '1:<slot>' a machine (the ack's slots map). */
  const ringsRef = useRef<Map<string, EcgPoint[]>>(new Map());
  const slotsRef = useRef<Record<string, number>>({});
  const rafRef = useRef<number | null>(null);
  const drawRef = useRef<() => void>(() => {});

  const selectedRing = useCallback((): EcgPoint[] => {
    if (machine === 'all') return ringsRef.current.get('0:0') ?? [];
    const slot = slotsRef.current[machine.toLowerCase()];
    if (slot === undefined) return [];
    return ringsRef.current.get('1:' + slot) ?? [];
  }, [machine]);

  // The draw reads the latest controls and tokens; the subscription below calls it through the ref.
  const draw = useCallback(() => {
    const canvas = canvasRef.current;
    if (canvas === null) return;
    const cssWidth = canvas.clientWidth;
    const cssHeight = canvas.clientHeight;
    if (cssWidth === 0 || cssHeight === 0) return;
    const dpr = window.devicePixelRatio || 1;
    const bufferWidth = Math.round(cssWidth * dpr);
    const bufferHeight = Math.round(cssHeight * dpr);
    if (canvas.width !== bufferWidth) canvas.width = bufferWidth;
    if (canvas.height !== bufferHeight) canvas.height = bufferHeight;
    const ctx = canvas.getContext('2d');
    if (ctx === null) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssWidth, cssHeight);
    const color = {
      wireIn: tokenColor(TOKEN.wireIn, '#16a34a'),
      wireOut: tokenColor(TOKEN.wireOut, '#d97706'),
      tunnelIn: tokenColor(TOKEN.tunnelIn, '#3b82f6'),
      tunnelOut: tokenColor(TOKEN.tunnelOut, '#8b5cf6'),
      grid: tokenColor(TOKEN.grid, 'rgba(128,128,128,0.25)'),
      faint: tokenColor(TOKEN.faint, '#888888'),
    };
    const ring = selectedRing();
    const yMax = niceMax(seriesMax(ring, overlay));
    // The grid: baseline, half and top.
    ctx.strokeStyle = color.grid;
    ctx.lineWidth = 1;
    for (const fraction of [0, 0.5, 1]) {
      const y = Math.round(cssHeight - fraction * cssHeight) + 0.5;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(cssWidth, y);
      ctx.stroke();
    }
    const trace = (pick: (point: EcgPoint) => number, stroke: string, dashed: boolean) => {
      const xy = traceXY(ring, pick, cssWidth, cssHeight, yMax);
      if (xy.length === 0) return;
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 1.5;
      ctx.setLineDash(dashed ? [4, 3] : []);
      ctx.beginPath();
      xy.forEach(([x, y], i) => {
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      });
      ctx.stroke();
      ctx.setLineDash([]);
    };
    trace((p) => p.wireIn, color.wireIn, false);
    trace((p) => p.wireOut, color.wireOut, false);
    if (overlay) {
      trace((p) => p.tunnelIn, color.tunnelIn, true);
      trace((p) => p.tunnelOut, color.tunnelOut, true);
    }
    // The current values, drawn on the canvas in the trace colours.
    const last = ring.length > 0 ? ring[ring.length - 1] : null;
    ctx.font = '12px ' + (getComputedStyle(document.body).fontFamily || 'sans-serif');
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    ctx.fillStyle = color.wireIn;
    ctx.fillText(t('usage.in') + ' ' + formatRate(last?.wireIn ?? 0), 8, 6);
    ctx.fillStyle = color.wireOut;
    ctx.fillText(t('usage.out') + ' ' + formatRate(last?.wireOut ?? 0), 8, 22);
    if (overlay) {
      ctx.fillStyle = color.tunnelIn;
      ctx.fillText(t('usage.in') + ' ' + formatRate(last?.tunnelIn ?? 0), 8, 38);
      ctx.fillStyle = color.tunnelOut;
      ctx.fillText(t('usage.out') + ' ' + formatRate(last?.tunnelOut ?? 0), 8, 54);
    }
    ctx.fillStyle = color.faint;
    ctx.textAlign = 'right';
    ctx.fillText(formatRate(yMax), cssWidth - 8, 6);
    ctx.textAlign = 'left';
  }, [overlay, selectedRing, t]);
  drawRef.current = draw;

  const scheduleDraw = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      drawRef.current();
    });
  }, []);

  // One 'all' traffic subscription for the page load of this component; the rings hold every
  // series, the selector and the overlay pick client-side (D2: no re-subscribe per toggle).
  useEffect(() => {
    const onDelivery = (delivery: BusDelivery) => {
      if (delivery.kind === 'subscribed') {
        slotsRef.current = { ...slotsRef.current, ...delivery.slots };
        return;
      }
      if (delivery.kind === 'snapshot-begin') {
        // A snapshot replaces the rings wholesale (the resync path).
        ringsRef.current.clear();
        scheduleDraw();
        return;
      }
      if (delivery.kind === 'samples') {
        for (const sample of delivery.samples) {
          const key = sample.kind + ':' + sample.slot;
          const ring = ringsRef.current.get(key) ?? [];
          ringsRef.current.set(key, appendPoint(ring, { ts: sample.ts, wireIn: sample.wireIn, wireOut: sample.wireOut, tunnelIn: sample.tunnelIn, tunnelOut: sample.tunnelOut }));
        }
        scheduleDraw();
        return;
      }
      if (delivery.kind === 'error') setRefusal(delivery.code);
    };
    const off = getBus().subscribe(['traffic'], 'all', onDelivery);
    const offState = getBus().onState(setBusState);
    return () => {
      off();
      offState();
    };
  }, [scheduleDraw]);

  // Redraw on a control or theme change, and on a resize (the observer also fires once on mount).
  useEffect(() => {
    scheduleDraw();
  }, [draw, theme, scheduleDraw]);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => scheduleDraw());
    observer.observe(canvas);
    return () => {
      observer.disconnect();
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [scheduleDraw]);

  const machineName = machine === 'all' ? t('usage.all_machines') : machines.find((m) => m.id === machine)?.name ?? machine;
  const badge = busState === 'live'
    ? { className: 'badge ok', text: t('bus.live') }
    : busState === 'connecting' || busState === 'reconnecting'
      ? { className: 'badge', text: t('bus.reconnecting') }
      : { className: 'badge', text: t('bus.stale') };

  return (
    <div className="card">
      <div className="cardbody ecg">
        <div className="ecgbar">
          <label>
            {t('usage.machine')}
            <select value={machine} onChange={(event) => setMachine(event.target.value)}>
              <option value="all">{t('usage.all_machines')}</option>
              {machines.map((m) => (
                <option key={m.id} value={m.id}>{m.name}</option>
              ))}
            </select>
          </label>
          <label className="check">
            <input type="checkbox" checked={overlay} onChange={(event) => setOverlay(event.target.checked)} />
            <span className="box" />
            <span>{t('usage.tunnel_overlay')}</span>
          </label>
          <span className={badge.className}>{badge.text}</span>
        </div>
        <canvas ref={canvasRef} className="ecgcanvas" role="img" aria-label={t('usage.ecg_aria', { machine: machineName })} />
        <p className="muted ecghint">{t('usage.ecg_hint')}</p>
        {refusal !== null && <p className="error" role="alert">{t('bus.error', { code: refusal })}</p>}
      </div>
    </div>
  );
}
