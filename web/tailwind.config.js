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
        border: "hsl(var(--border))",
        input: "hsl(var(--input))",
        ring: "hsl(var(--ring))",
        background: "hsl(var(--background))",
        foreground: "hsl(var(--foreground))",
        primary: {
          DEFAULT: "hsl(var(--primary))",
          foreground: "hsl(var(--primary-foreground))"
        },
        secondary: {
          DEFAULT: "hsl(var(--secondary))",
          foreground: "hsl(var(--secondary-foreground))"
        },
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
            background: "#f9f9f7",
            foreground: "#0b0b0b",
            content1: "#fcfcfb",
            content2: "#f0efec",
            primary: {
              DEFAULT: "#256abf",
              foreground: "#ffffff",
            },
            danger: {
              DEFAULT: "#d03b3b",
              foreground: "#ffffff",
            },
            success: {
              DEFAULT: "#0ca30c",
              foreground: "#ffffff",
            },
            warning: {
              DEFAULT: "#fab219",
              foreground: "#0b0b0b",
            },
          },
        },
        dark: {
          colors: {
            background: "#0d0d0d",
            foreground: "#f0efec",
            content1: "#1a1a19",
            content2: "#242423",
            primary: {
              DEFAULT: "#3987e5",
              foreground: "#0b0b0b",
            },
            danger: {
              DEFAULT: "#d03b3b",
              foreground: "#ffffff",
            },
            success: {
              DEFAULT: "#0ca30c",
              foreground: "#ffffff",
            },
            warning: {
              DEFAULT: "#fab219",
              foreground: "#0b0b0b",
            },
          },
        },
      },
    }),
  ],
};
