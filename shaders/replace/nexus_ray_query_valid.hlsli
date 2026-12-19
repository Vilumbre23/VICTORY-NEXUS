// NeoVI dd74cb9 and Clancy 34c733f0cb guard invalid replacement rays.
#ifndef NEXUS_RAY_QUERY_VALID_HLSLI
#define NEXUS_RAY_QUERY_VALID_HLSLI
// Do not start a hardware query for invalid spatial inputs. Keep the
// shader's existing no-hit path and do not modify any usable ray.
// DXR permits positive infinity for TMax; the caller checks the interval.
bool nexus_ray_vector_valid(float3 origin, float3 direction)
{
    return all(isfinite(origin)) && all(isfinite(direction)) && any(direction != 0.0f);
}
#endif
