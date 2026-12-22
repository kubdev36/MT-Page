/** Lịch nhắc hẹn's picture, as in Vpage: a light calendar with blue top and rings, and a blue clock on its corner. */
export function AppointmentIcon({ size = 44 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 48 48" aria-hidden className="shrink-0">
      {/* Page */}
      <rect x="4" y="8" width="34" height="32" rx="6" fill="#eef2f7" />
      <path d="M4 14a6 6 0 0 1 6-6h22a6 6 0 0 1 6 6v3H4z" fill="#3b82f6" />
      {/* Rings */}
      <rect x="11" y="4" width="4" height="9" rx="2" fill="#f59e0b" />
      <rect x="27" y="4" width="4" height="9" rx="2" fill="#f59e0b" />
      {/* Days */}
      {[0, 1, 2].map((row) =>
        [0, 1, 2].map((col) =>
          row === 2 && col === 2 ? null : (
            <rect key={`${row}${col}`} x={9 + col * 8} y={21 + row * 6} width="5" height="3.5" rx="1" fill="#c7d0dc" />
          ),
        ),
      )}
      {/* Clock */}
      <circle cx="35" cy="35" r="10" fill="#fff" />
      <circle cx="35" cy="35" r="8.5" fill="#3b82f6" />
      <circle cx="35" cy="35" r="6.5" fill="#dbeafe" />
      <path d="M35 30.5V35l3 2" fill="none" stroke="#1d4ed8" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
