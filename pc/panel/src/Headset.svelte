<script lang="ts">
  // Decorative headset illustration. Its LED lights up only while streaming.
  let { live }: { live: boolean } = $props();
</script>

<svg viewBox="0 0 450 284" fill="none" aria-hidden="true">
  <defs>
    <linearGradient id="case" x1="0" y1="0" x2=".74" y2="1">
      <stop stop-color="#d7e7ff"/>
      <stop offset=".24" stop-color="#f3f8ff"/>
      <stop offset=".64" stop-color="#b8d0f7"/>
      <stop offset="1" stop-color="#89a7d8"/>
    </linearGradient>
    <linearGradient id="rim" x1=".2" y1="0" x2=".8" y2="1">
      <stop stop-color="#e4efff"/>
      <stop offset=".25" stop-color="#97b9ef"/>
      <stop offset=".7" stop-color="#5876b6"/>
      <stop offset="1" stop-color="#85a9e2"/>
    </linearGradient>
    <linearGradient id="face" x1=".16" y1="0" x2=".93" y2="1">
      <stop stop-color="#5976af"/>
      <stop offset=".17" stop-color="#273e6b"/>
      <stop offset=".57" stop-color="#09162e"/>
      <stop offset="1" stop-color="#1b315c"/>
    </linearGradient>
    <linearGradient id="lens" x1=".5" y1="0" x2=".34" y2=".85">
      <stop stop-color="#bbcfee" stop-opacity=".65"/>
      <stop offset=".48" stop-color="#7097dc" stop-opacity=".12"/>
      <stop offset="1" stop-color="#355296" stop-opacity="0"/>
    </linearGradient>
    <linearGradient id="strap" x1=".1" y1="0" x2=".76" y2="1">
      <stop stop-color="#223e76"/>
      <stop offset=".5" stop-color="#0b1836"/>
      <stop offset="1" stop-color="#223560"/>
    </linearGradient>
    <linearGradient id="band" x1="0" y1=".5" x2="1" y2=".5">
      <stop stop-color="#a6bfe7"/>
      <stop offset=".15" stop-color="#6887c3"/>
      <stop offset=".5" stop-color="#a2bfef"/>
      <stop offset="1" stop-color="#ddecfe"/>
    </linearGradient>
    <radialGradient id="soft">
      <stop stop-color="#05112f" stop-opacity=".65"/>
      <stop offset="1" stop-color="#05112f" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <g transform="rotate(-12 235 148)">
    <ellipse cx="237" cy="148" rx="211" ry="110" stroke="#94b7ff" opacity=".19"/>
    <ellipse cx="237" cy="148" rx="181" ry="94" stroke="#abc6ff" opacity=".33" stroke-dasharray="2 7"/>
    <circle cx="85" cy="72" r="3" fill="#a3caff"/>
    <circle cx="392" cy="222" r="3" fill="#cbdfff"/>
  </g>
  <ellipse cx="224" cy="251" rx="143" ry="24" fill="url(#soft)"/>
  <g transform="rotate(-9 228 153)">
    <path d="M128 129Q125 72 210 64Q255 57 302 75L363 96Q379 101 379 131V162L306 165Q290 98 158 139Z" fill="url(#strap)" stroke="#718fc8" stroke-width="2"/>
    <path d="M136 105Q155 61 231 58Q259 55 299 66L363 87Q389 96 388 132L385 155L348 151L348 132Q347 111 322 106L260 86Q222 72 201 78Q171 81 160 108Z" fill="url(#band)"/>
    <path d="M142 98Q174 49 255 59Q288 62 356 86Q386 93 387 123" stroke="#fff" stroke-opacity=".7" stroke-width="1.8"/>
    <path d="M330 101L369 114Q380 118 386 136L382 175L336 178Q353 137 330 101Z" fill="url(#strap)"/>
    <path d="M362 143Q383 139 387 151T371 177L281 201L277 158Z" fill="url(#case)" stroke="#99b2e4"/>
    <path d="M144 90C201 81 256 89 296 104Q324 116 322 169Q320 214 280 224L153 207Z" fill="#152744"/>
    <path d="M100 108Q133 82 191 86Q264 88 310 111Q331 124 321 191Q317 211 294 221Q263 235 241 219L155 201L110 183Z" fill="url(#case)" stroke="#b8d3ff" stroke-width="1.5"/>
    <path d="M276 105Q311 111 319 127L324 147Q322 125 313 118Q300 107 284 105" fill="#fffffe"/>
    <path d="M102 103C137 86 228 92 272 107Q304 116 303 152L298 197Q294 229 264 229L228 225Q216 224 203 207Q194 197 182 194Q171 192 162 199Q150 211 124 205L98 199Q79 193 78 163L78 139Q79 115 102 103Z" fill="url(#rim)" stroke="#d8e6ff" stroke-width="1.5"/>
    <path d="M105 106C144 91 229 99 267 112Q295 122 293 153L288 193Q285 221 260 222L231 218Q218 217 206 202Q196 189 181 188Q169 187 159 194Q146 205 125 199L102 194Q84 188 84 163L84 139Q84 115 105 106Z" fill="url(#face)" stroke="#0c1c40" stroke-width="2"/>
    <path d="M101 114C136 95 236 102 269 119Q282 126 285 141Q211 118 89 160Q85 130 101 114Z" fill="url(#lens)"/>
    <path d="M110 108Q158 94 224 106" stroke="#e3f3ff" stroke-opacity=".6" stroke-width="1.4" stroke-linecap="round"/>
    {#each [[103, 129], [267, 137], [106, 176], [267, 199]] as p}
      <circle cx={p[0]} cy={p[1]} r="6" fill="#080e20" stroke="#526792"/>
      <circle cx={p[0]} cy={p[1]} r="2.7" fill="#3c5685"/>
      <circle cx={p[0] + 1} cy={p[1] - 1} r="1.2" fill="#739bd9"/>
    {/each}
    <rect x="163" y="147" width="41" height="15" rx="7.5" fill="#060f23" stroke="#38527f" transform="rotate(6 163 147)"/>
    <circle cx="173" cy="155" r="3.7" fill="#182846" stroke="#364b77"/>
    <circle cx="194" cy="158" r="3.7" fill="#182846" stroke="#364b77"/>
    <path d="M316 155L354 146Q365 144 365 157Q365 166 355 168L316 180Z" fill="url(#case)" stroke="#92aedd"/>
    <path d="M326 162L342 158" stroke={live ? "#1da879" : "#7794c3"} stroke-width="3" stroke-linecap="round"/>
    <path d="M164 89L197 90" stroke="#aec4ea" stroke-width="3.5" stroke-linecap="round"/>
  </g>
</svg>
