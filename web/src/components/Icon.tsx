const icons = {
  folder: <path d="M1.5 4V3h5l2 2h6v8h-13z" />,
  run: <path d="M4 2.5v11L13 8z" fill="currentColor" stroke="none" />,
  pause: <path d="M5.5 3v10M10.5 3v10" strokeWidth="3" strokeLinecap="butt" />,
  step: <><path d="M3 3v10l7-5z" fill="currentColor" stroke="none" /><path d="M12.5 3v10" /></>,
  reset: <><path d="M3 8a5 5 0 1 0 1.6-3.7" /><path d="M3 2.5v3h3" /></>,
  share: <><path d="M8 10V2.5M5 5l3-3 3 3" /><path d="M3 9v4h10V9" /></>,
  connect: <path d="M8 3v10M3 8h10" />,
  settings: <>
    <path d="M2 4.5h7M12.5 4.5H14M2 11.5h1.5M7 11.5h7" />
    <circle cx="10.7" cy="4.5" r="1.8" /><circle cx="5.2" cy="11.5" r="1.8" />
  </>,
  close: <path d="M4 4l8 8M12 4l-8 8" />,
  down: <path d="M3 5l5 5 5-5" />,
};

export function Icon({ name }: { name: keyof typeof icons }) {
  return <svg className="icon" width="16" height="16" viewBox="0 0 16 16" fill="none"
    stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {icons[name]}
  </svg>;
}
