export default {
  mode: "production",
  entry: "./main.js",
  output: {
    path: process.cwd() + "/out-webpack",
    filename: "main.js",
    publicPath: "auto",
  },
  performance: { hints: false },
};
