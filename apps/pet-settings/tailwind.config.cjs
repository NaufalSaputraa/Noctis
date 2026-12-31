/** @type {import('tailwindcss').Config} */
module.exports = {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      colors: {
        base: "#070B19",
        surface: "#0E152B",
        borderline: "#25325C",
        accent: "#6366F1",
        highlight: "#818CF8",
        ink: "#EEF2FF",
        muted: "#94A3B8",
      },
    },
  },
  plugins: [],
};
