// V8 の Math.* と、末尾のビットまで同じ答えを出す関数
#pragma once
extern "C" {
double ttw_math_sin(double); double ttw_math_cos(double); double ttw_math_tan(double); double ttw_math_atan2(double, double); double ttw_math_pow(double, double);
double ttw_math_asin(double); double ttw_math_acos(double); double ttw_math_atan(double); double ttw_math_log(double); double ttw_math_exp(double);
}
