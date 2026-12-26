// V8 (15.6、Electron 45) の Math.* は LLVM libc の正しく丸める関数なので、同じ版のものをそのまま使う (native/third_party/llvm-libc)。
// 版が違って答えがずれるときは、読み込み時の突き合わせ (native/preload.cjs の checkMath) で気づき、native 版を使わない
#define LIBC_NAMESPACE __llvm_libc_ttw
#include "shared/math/acos.h"
#include "shared/math/asin.h"
#include "shared/math/atan.h"
#include "shared/math/atan2.h"
#include "shared/math/cos.h"
#include "shared/math/exp.h"
#include "shared/math/log.h"
#include "shared/math/sin.h"
#include "shared/math/tan.h"
#include "vmath.h"
#include <cmath>
#include <limits>
namespace L = LIBC_NAMESPACE::shared;

extern "C" {
double ttw_math_sin(double x) { return L::sin(x); }
double ttw_math_cos(double x) { return L::cos(x); }
double ttw_math_tan(double x) { return L::tan(x); }
double ttw_math_asin(double x) { return L::asin(x); }
double ttw_math_acos(double x) { return L::acos(x); }
double ttw_math_atan(double x) { return L::atan(x); }
double ttw_math_atan2(double y, double x) { return L::atan2(y, x); }
double ttw_math_log(double x) { return L::log(x); }
double ttw_math_exp(double x) { return L::exp(x); }
double ttw_math_pow(double x, double y) {
    // JS の決まり: 指数が NaN なら NaN。底が ±1 で指数が ±∞ も NaN
    if (std::isnan(y) || (std::isinf(y) && (x == 1 || x == -1))) return std::numeric_limits<double>::quiet_NaN();
    if (y == 2) return x * x;
    if (y == 0.5) return std::isinf(x) ? std::numeric_limits<double>::infinity() : std::sqrt(x + 0);
    // V8 は、累乗だけは OS の数学ライブラリに任せている (--use-std-math-pow)
    return std::pow(x, y);
}
}
