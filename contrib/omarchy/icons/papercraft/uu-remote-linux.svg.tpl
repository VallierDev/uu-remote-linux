<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 128 128">
  <!-- Original artwork for uu-remote-linux, licensed under GPL-3.0-or-later with the project. -->
  <title>UU Remote Linux</title>
  <desc>Two layered paper windows with a capital U.</desc>
  <defs>
    <linearGradient id="paper" x2="100%" y2="100%">
      <stop stop-color="{{ icon_paper }}"/>
      <stop offset="1" stop-color="{{ mix icon_paper icon_orange 18% }}"/>
    </linearGradient>
    <linearGradient id="rear" x2="100%" y2="100%">
      <stop stop-color="{{ mix icon_orange icon_paper 24% }}"/>
      <stop offset="1" stop-color="{{ icon_orange }}"/>
    </linearGradient>
  </defs>
  <rect x="37" y="22" width="79" height="68" rx="11" fill="{{ icon_shadow }}"/>
  <rect x="33" y="17" width="79" height="68" rx="11" fill="url(#rear)" stroke="{{ icon_edge }}" stroke-width="1.5"/>
  <path d="M34 34h77" stroke="{{ mix icon_orange icon_contrast 35% }}" stroke-width="2"/>
  <path d="M91 26h10" stroke="{{ icon_paper }}" stroke-width="4" stroke-linecap="round"/>
  <rect x="16" y="43" width="86" height="67" rx="11" fill="{{ icon_shadow }}"/>
  <rect x="12" y="38" width="86" height="67" rx="11" fill="url(#paper)" stroke="{{ icon_edge }}" stroke-width="1.5"/>
  <path d="M13 54h84" stroke="{{ mix icon_paper icon_contrast 22% }}" stroke-width="2"/>
  <circle cx="23" cy="46.5" r="2.5" fill="{{ icon_ink }}"/>
  <circle cx="31" cy="46.5" r="2.5" fill="{{ icon_orange }}"/>
  <path d="M39 65v12a16 16 0 0 0 32 0V65" fill="none" stroke="{{ icon_contrast }}" stroke-width="12" stroke-linecap="round"/>
</svg>
