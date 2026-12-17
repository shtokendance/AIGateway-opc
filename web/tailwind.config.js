/* eslint-env node */
import { heroui } from "@heroui/react";

/** @type {import('tailwindcss').Config} */
export default {
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
    "./node_modules/@heroui/theme/dist/**/*.{js,ts,jsx,tsx}",
    "./node_modules/.pnpm/@heroui+theme*/node_modules/@heroui/theme/dist/**/*.{js,ts,jsx,tsx}"
  ],
  darkMode: "class",
  theme: {
    extend: {
      colors: {
        canvas: "var(--color-canvas)",
        shell: "var(--color-paper)",
        lime: {
          DEFAULT: "var(--color-lime)",
          strong: "var(--color-lime-strong)",
          ink: "var(--color-lime-ink)",
        },
        lavender: {
          DEFAULT: "var(--color-lavender)",
          soft: "var(--color-lavender-soft)",
          strong: "var(--color-lavender-strong)",
          ink: "var(--color-lavender-ink)",
        },
        peach: {
          DEFAULT: "var(--color-peach)",
          ink: "var(--color-peach-ink)",
        },
        border: "hsl(var(--border))",
        input: "hsl(var(--input))",
        ring: "hsl(var(--ring))",
        destructive: {
          DEFAULT: "hsl(var(--destructive))",
          foreground: "hsl(var(--destructive-foreground))"
        },
        muted: {
          DEFAULT: "hsl(var(--muted))",
          foreground: "hsl(var(--muted-foreground))"
        },
        accent: {
          DEFAULT: "hsl(var(--accent))",
          foreground: "hsl(var(--accent-foreground))"
        },
        popover: {
          DEFAULT: "hsl(var(--popover))",
          foreground: "hsl(var(--popover-foreground))"
        },
        card: {
          DEFAULT: "hsl(var(--card))",
          foreground: "hsl(var(--card-foreground))"
        }
      },
      borderRadius: {
        lg: "var(--radius)",
        md: "calc(var(--radius) - 2px)",
        sm: "calc(var(--radius) - 4px)"
      }
    }
  },
  plugins: [
    heroui({
      themes: {
        light: {
          colors: {
            background: "#f6f6f6",
            foreground: "#18181b",
            content1: "#ffffff",
            content2: "#f4f4f5",
            content3: "#e4e4e7",
            content4: "#d4d4d8",
            divider: "rgba(24, 24, 27, 0.07)",
            focus: "#6d4ae0",
            primary: {
              50: "#f4f4f7",
              100: "#e9e3fa",
              200: "#ddd5f8",
              300: "#b7a6f5",
              400: "#8b6ff0",
              500: "#3f3f46",
              600: "#27272a",
              700: "#18181b",
              DEFAULT: "#18181b",
              foreground: "#ffffff",
            },
            secondary: {
              50: "#f4f4f5",
              100: "#e4e4e7",
              200: "#d4d4d8",
              500: "#52525b",
              DEFAULT: "#3f3f46",
              foreground: "#ffffff",
            },
            success: {
              50: "#e8faf0",
              100: "#d1f4e0",
              500: "#17c964",
              600: "#12a150",
              DEFAULT: "#17c964",
              foreground: "#ffffff",
            },
            warning: {
              50: "#fefce8",
              100: "#fdedd3",
              500: "#f5a524",
              DEFAULT: "#f5a524",
              foreground: "#ffffff",
            },
            danger: {
              50: "#fee7ef",
              100: "#fdd0df",
              500: "#f31260",
              DEFAULT: "#f31260",
              foreground: "#ffffff",
            },
          },
        },
        dark: {
          colors: {
            background: "#000000",
            foreground: "#fafafa",
            content1: "#18181b",
            content2: "#27272a",
            content3: "#3f3f46",
            content4: "#52525b",
            divider: "rgba(255, 255, 255, 0.08)",
            focus: "#a78bfa",
            primary: {
              50: "#27272a",
              100: "#3f3f46",
              200: "#52525b",
              400: "#d4d4d8",
              500: "#e4e4e7",
              600: "#f4f4f5",
              DEFAULT: "#fafafa",
              foreground: "#18181b",
            },
            secondary: {
              50: "#18181b",
              100: "#27272a",
              500: "#a1a1aa",
              DEFAULT: "#27272a",
              foreground: "#fafafa",
            },
            success: {
              50: "#052e16",
              100: "#095028",
              500: "#17c964",
              DEFAULT: "#17c964",
              foreground: "#052e16",
            },
            warning: {
              50: "#312107",
              500: "#f5a524",
              DEFAULT: "#f5a524",
              foreground: "#1c1917",
            },
            danger: {
              50: "#310413",
              500: "#f31260",
              DEFAULT: "#f31260",
              foreground: "#ffffff",
            },
          },
        },
      },
    }),
  ],
};
