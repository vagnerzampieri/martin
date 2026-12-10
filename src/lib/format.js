/**
 * SQLite stores created_at as local time ("YYYY-MM-DD HH:MM:SS", from
 * datetime('now', 'localtime')). An ISO string without an offset is parsed as
 * local time, so swap the space for "T" and add no zone.
 * @param {string} dateStr
 */
export function formatDate(dateStr) {
  return new Date(dateStr.replace(" ", "T")).toLocaleString("pt-BR");
}

/** @param {number} secs */
export function formatDuration(secs) {
  const m = Math.floor(secs / 60);
  const s = Math.round(secs % 60);
  return `${m}min ${s}s`;
}
