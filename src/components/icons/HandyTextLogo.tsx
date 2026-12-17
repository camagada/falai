const APP_NAME = "Falai";

const HandyTextLogo = ({
  width,
  height,
  className,
}: {
  width?: number;
  height?: number;
  className?: string;
}) => {
  return (
    <svg
      width={width}
      height={height}
      className={className}
      viewBox="0 0 930 328"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
    >
      <text
        x="465"
        y="250"
        textAnchor="middle"
        fontSize="270"
        fontWeight="900"
        fontFamily="var(--font-display), system-ui, sans-serif"
        strokeWidth="26"
        strokeLinejoin="round"
        paintOrder="stroke"
        style={{
          fill: "var(--color-wordmark)",
          stroke: "var(--color-wordmark-stroke)",
        }}
      >
        {APP_NAME}
      </text>
    </svg>
  );
};

export default HandyTextLogo;
