/* The small photos the About figures work on. Drawn here, no image files. */
export function Photos() {
  return (
    <svg width="0" height="0" style={{ position: 'absolute' }} aria-hidden focusable="false">
      <defs>
    <linearGradient id="abp-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#6b5079"/><stop offset=".55" stopColor="#b98a9c"/><stop offset=".78" stopColor="#e2b4a6"/></linearGradient>
    <radialGradient id="abp-glow" cx=".5" cy=".5" r=".5"><stop offset="0" stopColor="#fff1dc" stopOpacity=".95"/><stop offset="1" stopColor="#ffe3cc" stopOpacity="0"/></radialGradient>
    <linearGradient id="abp-sea-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#7fb0d6"/><stop offset=".7" stopColor="#e9dcc6"/></linearGradient>
    <linearGradient id="abp-sea" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#2f6f99"/><stop offset="1" stopColor="#4f97bb"/></linearGradient>
    <linearGradient id="abp-dusk" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#e3a07f"/><stop offset=".6" stopColor="#f2c79c"/></linearGradient>
    <linearGradient id="abp-lake-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#b9d2dd"/><stop offset="1" stopColor="#eef0e8"/></linearGradient>
    <linearGradient id="abp-lake" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#7fa6b8"/><stop offset="1" stopColor="#a9c6d1"/></linearGradient>
  <symbol id="abp-ph-dune" viewBox="0 0 224 150" preserveAspectRatio="xMidYMid slice">
    <rect width="224" height="150" fill="url(#abp-sky)"/>
    <circle cx="98" cy="84" r="36" fill="url(#abp-glow)"/>
    <circle cx="98" cy="84" r="8.5" fill="#fff4e4"/>
    <path d="M0 98 C30 92 52 84 78 88 S120 80 148 86 S196 92 224 88 V150 H0Z" fill="#c4898a"/>
    <path d="M0 112 C40 104 70 108 104 102 S170 98 224 108 V150 H0Z" fill="#9c6873"/>
    <path d="M0 124 C50 118 92 126 140 120 S200 118 224 122 V150 H0Z" fill="#5e3e4f"/>
    <path d="M0 138 C60 132 120 136 224 134 V150 H0Z" fill="#2f2028"/>
  </symbol>
  <symbol id="abp-ph-beach" viewBox="0 0 224 150" preserveAspectRatio="xMidYMid slice">
    <rect width="224" height="150" fill="url(#abp-sea-sky)"/>
    <circle cx="164" cy="44" r="24" fill="url(#abp-glow)"/>
    <circle cx="164" cy="44" r="9" fill="#fff8ea"/>
    <path d="M0 84 H224 V112 H0Z" fill="url(#abp-sea)"/>
    <path d="M0 92 C40 90 80 94 120 91 S190 90 224 93" stroke="#8fc2dc" strokeWidth="1.5" fill="none" opacity=".7"/>
    <path d="M0 104 C50 98 110 108 160 100 S210 98 224 99 V150 H0Z" fill="#e6cf9f"/>
    <path d="M0 104 C50 98 110 108 160 100 S210 98 224 99 V104 C200 104 170 106 140 108 S60 110 0 112Z" fill="#cfe5ea" opacity=".75"/>
    <path d="M58 126 L60 92" stroke="#5c5146" strokeWidth="2"/>
    <path d="M40 96 Q60 78 82 92 Z" fill="#2f6f73"/><path d="M50 92 Q60 82 70 91 Z" fill="#f0c75e"/>
    <rect x="70" y="118" width="26" height="7" rx="2" fill="#f4efe6"/>
  </symbol>
  <symbol id="abp-ph-harbor" viewBox="0 0 224 150" preserveAspectRatio="xMidYMid slice">
    <rect width="224" height="150" fill="url(#abp-dusk)"/>
    <circle cx="60" cy="66" r="30" fill="url(#abp-glow)"/>
    <path d="M0 70 C26 54 52 50 80 60 C108 70 120 44 150 40 C176 36 200 52 224 50 V120 H0Z" fill="#7c6266"/>
    <g fill="#f4efe6"><rect x="96" y="58" width="12" height="10"/><rect x="112" y="52" width="10" height="12"/><rect x="128" y="48" width="14" height="10"/><rect x="146" y="46" width="10" height="11"/><rect x="160" y="50" width="12" height="9"/><rect x="104" y="72" width="14" height="10"/><rect x="124" y="66" width="10" height="12"/><rect x="140" y="64" width="13" height="10"/><rect x="176" y="56" width="10" height="10"/></g>
    <g fill="#c98a63"><path d="M95 58 l7-6 7 6z"/><path d="M127 48 l8-6 8 6z"/><path d="M159 50 l7-5 7 5z"/></g>
    <path d="M0 102 H224 V150 H0Z" fill="#3f5068"/>
    <path d="M0 108 C40 106 90 110 130 107 S200 106 224 108" stroke="#f2c79c" strokeWidth="1.2" fill="none" opacity=".55"/>
    <path d="M38 118 h40 l-6 8 h-28z" fill="#f4efe6"/><path d="M56 118 V100 l14 16z" fill="#efe3cf"/>
    <path d="M150 126 h30 l-5 6 h-21z" fill="#2a2a32"/>
  </symbol>
  <symbol id="abp-ph-lake" viewBox="0 0 224 150" preserveAspectRatio="xMidYMid slice">
    <rect width="224" height="150" fill="url(#abp-lake-sky)"/>
    <path d="M0 92 L44 46 L70 70 L104 30 L146 78 L172 56 L224 96 V110 H0Z" fill="#8a9fab"/>
    <path d="M104 30 L118 46 L110 44 L104 50 L96 42Z M44 46 L54 57 L46 55 L38 53Z" fill="#f5f6f3"/>
    <path d="M0 98 L30 78 L62 92 L96 70 L134 96 L176 80 L224 100 V112 H0Z" fill="#6c8492"/>
    <path d="M0 104 H224 V150 H0Z" fill="url(#abp-lake)"/>
    <path d="M0 104 L30 116 L62 108 L96 124 L134 106 L176 116 L224 104Z" fill="#6c8492" opacity=".35"/>
    <g fill="#3e5a4c"><path d="M12 106 l7-22 7 22z"/><path d="M24 106 l6-17 6 17z"/><path d="M190 106 l7-24 7 24z"/><path d="M203 106 l6-16 6 16z"/></g>
    <path d="M0 136 C40 130 90 140 140 134 S200 132 224 136 V150 H0Z" fill="#4f6b56"/>
  </symbol>
      </defs>
    </svg>
  );
}

export type Photo = 'dune' | 'beach' | 'harbor' | 'lake';
export const Pic = ({ p }: { p: Photo }) => <svg viewBox="0 0 224 150" preserveAspectRatio="xMidYMid slice"><use href={`#abp-ph-${p}`} /></svg>;
